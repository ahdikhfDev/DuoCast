//! Egui application shell.
//!
//! Phase 1 deliberately stops at a live, editable preview. Capture, QUIC transport
//! and RTMP encoding appear in later phases; the UI labels that boundary instead of
//! pretending a stream is running.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use duocast_audio::{Levels, MixClock};
use duocast_capture::{
    AudioKind, AudioLevels, CaptureEngine, CaptureStatus, MonitorInfo, SharedFrame,
    SharedTextureInfo,
};
use duocast_compositor::Compositor;
use duocast_core::config::Config;
use duocast_core::error::UiError;
use duocast_core::ids::{format_pair_code, new_pair_code, normalize_pair_code};
use duocast_core::paths::AppPaths;
use duocast_core::scene::Scene;
use duocast_core::state::{AppMode, AppPhase};
use duocast_output::{
    AudioSettings, LiveEndpoint, LiveSession, LiveStatus, SubmitResult, VideoSettings,
    rtmp_url_with_key,
};
use duocast_session::{AgentEvent, AgentLink, DiscoveredHost, Discovery, HostEvent, HostLink};
use duocast_storage::{Database, Destination, SceneSummary, SecretStore};

pub use crate::theme::install;

use crate::dialogs;
use crate::dialogs::{DestinationForm, DiagnosticsState};
use crate::preview::CanvasState;
use crate::{screens, theme, widgets};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    RoleSelect,
    Host,
    Agent,
}

#[derive(Debug, Clone)]
pub struct Bootstrap {
    pub mode: AppMode,
    pub screen: Option<Screen>,
    pub agent_code: Option<String>,
    /// Development/CI helper: capture the first settled frame and exit.
    pub screenshot: Option<std::path::PathBuf>,
    pub screenshot_frames: u64,
    pub open_settings: bool,
    pub open_diagnostics: bool,
    pub auto_capture: bool,
    pub host_pairing: bool,
    pub auto_approve: bool,
    pub join_host: Option<String>,
    pub discover: bool,
    pub auto_join: bool,
    pub auto_live: bool,
}

impl Default for Bootstrap {
    fn default() -> Self {
        Self {
            mode: AppMode::Host,
            screen: None,
            agent_code: None,
            screenshot: None,
            screenshot_frames: 40,
            open_settings: false,
            open_diagnostics: false,
            auto_capture: false,
            host_pairing: false,
            auto_approve: false,
            join_host: None,
            discover: false,
            auto_join: false,
            auto_live: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastKind {
    Info,
    Success,
    Warning,
    Error,
}

/// Background TCP reachability test for a destination row.
pub struct DestinationTest {
    pub receiver: Option<std::sync::mpsc::Receiver<Result<duocast_output::EndpointTest, String>>>,
    pub result: Option<Result<duocast_output::EndpointTest, String>>,
    pub started: Instant,
}

#[derive(Debug, Clone)]
pub struct Toast {
    pub message: String,
    pub kind: ToastKind,
    pub created: Instant,
}

#[derive(Debug, Clone)]
pub struct PendingPair {
    pub id: u64,
    pub device: String,
    pub platform: String,
    pub remote: String,
    pub sas: String,
}

pub struct AgentState {
    pub code: String,
    pub host_addr: String,
    pub host_room: Option<String>,
    pub monitor: usize,
    pub system_audio: bool,
    pub microphone: bool,
    pub preview_mode: bool,
    pub started: Option<Instant>,
}

impl AgentState {
    fn new(code: Option<String>) -> Self {
        Self {
            code: code.unwrap_or_default(),
            host_addr: "127.0.0.1:47800".to_owned(),
            host_room: None,
            monitor: 0,
            system_audio: true,
            microphone: false,
            preview_mode: false,
            started: None,
        }
    }

    pub fn code_is_valid(&self) -> bool {
        normalize_pair_code(&self.code).is_some()
    }
}

pub struct DuoCastApp {
    pub paths: AppPaths,
    pub config: Config,
    pub config_edit: Option<Config>,
    pub config_dirty: bool,
    pub db: Option<Database>,
    pub secrets: SecretStore,
    pub scene: Scene,
    pub scene_summaries: Vec<SceneSummary>,
    pub scene_dirty: bool,
    pub destinations: Vec<Destination>,
    pub destination_tests: HashMap<String, DestinationTest>,
    pub mode: AppMode,
    pub screen: Screen,
    pub phase: AppPhase,
    pub(crate) canvas: CanvasState,
    pub capture: Option<CaptureEngine>,
    pub capture_texture: Option<egui::TextureHandle>,
    pub capture_frame_size: Option<(u32, u32)>,
    pub last_capture_sequence: u64,
    pub audio_levels: AudioLevels,
    pub mixer: MixClock,
    pub mix_levels: Levels,
    pub remote_audio_levels: Levels,
    pub monitors: Vec<MonitorInfo>,
    pub selected_monitor: usize,
    pub capture_intent: bool,
    pub monitor_poll_at: Instant,
    pub audio_device_ids: (Option<String>, Option<String>),
    pub audio_poll_at: Instant,
    pub capture_stalled: bool,
    pub capture_shared: bool,
    pub shared_imported: bool,
    pub shared_key: Option<(isize, u32, u32)>,
    pub active_shared_slot: Option<usize>,
    pub last_shared_sequence: u64,
    pub shared_texture_ids: Vec<egui::TextureId>,
    pub capture_fps: f32,
    pub capture_stats_at: Instant,
    pub capture_stats_sequence: u64,
    pub gpu: Option<eframe::egui_wgpu::RenderState>,
    pub compositor: Option<Compositor>,
    pub program_texture_id: Option<egui::TextureId>,
    pub last_test_pattern_upload: Instant,
    pub live: Option<LiveSession>,
    pub live_status: LiveStatus,
    pub live_audio: Vec<f32>,
    pub live_dropped_audio_frames: u64,
    pub live_last_frame_at: Instant,
    pub live_session_id: Option<i64>,
    pub disk_check_at: Instant,
    pub disk_warned: bool,
    pub live_frame_audio: Option<Vec<f32>>,
    pub host_link: Option<HostLink>,
    pub agent_link: Option<AgentLink>,
    pub discovery: Option<Discovery>,
    pub discovered_hosts: Vec<DiscoveredHost>,
    pub discovering: bool,
    pub pending_pair: Option<PendingPair>,
    pub host_listen_addr: Option<String>,
    pub host_started_at: Instant,
    pub host_trusted_peer: bool,
    pub host_rtt_ms: Option<u32>,
    pub host_av_skew_us: Option<i64>,
    pub host_peer_stats: Option<(u32, f32)>,
    pub host_target_kbps: Option<u32>,
    pub remote_frame_size: Option<(u32, u32)>,
    pub remote_sequence: u64,
    pub link_status: String,
    pub agent_link_sas: Option<String>,
    pub agent_rtt_ms: Option<u32>,
    pub agent_bitrate_kbps: Option<u32>,
    pub agent_fingerprint: Option<String>,
    pub agent_tls_pinned: bool,
    pub last_agent_submit: Instant,
    pub auto_approve: bool,
    pub auto_join_discovered: bool,
    pub agent: AgentState,
    pub toast: Option<Toast>,
    pub banner: Option<UiError>,
    pub preview_notice_dismissed: bool,
    pub show_settings: bool,
    pub show_diagnostics: bool,
    pub show_preview: bool,
    pub show_destination_editor: bool,
    pub destination_form: Option<DestinationForm>,
    pub diagnostics: DiagnosticsState,
    pub show_about: bool,
    pub screenshot: Option<std::path::PathBuf>,
    pub screenshot_frames: u64,
    pub screenshot_requested: bool,
    pub frames_rendered: u64,
    pub last_update: Instant,
    pub smoothed_dt: f32,
    pub started_at: Instant,
    pub is_fullscreen: bool,
    pub ui_scale_applied: f32,
    pub now: f64,
}

impl DuoCastApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        paths: AppPaths,
        config: Config,
        config_warning: Option<String>,
        db: Option<Database>,
        bootstrap: Bootstrap,
    ) -> Self {
        theme::install(&cc.egui_ctx, config.general.ui_scale);

        let mut app = Self {
            paths,
            config,
            config_edit: None,
            config_dirty: false,
            db,
            secrets: SecretStore::default(),
            scene: Scene::default(),
            scene_summaries: Vec::new(),
            scene_dirty: false,
            destinations: Vec::new(),
            destination_tests: HashMap::new(),
            mode: bootstrap.mode,
            screen: bootstrap.screen.unwrap_or(if config_warning.is_some() {
                Screen::Host
            } else {
                Screen::RoleSelect
            }),
            phase: AppPhase::Ready,
            canvas: CanvasState::default(),
            capture: None,
            capture_texture: None,
            capture_frame_size: None,
            last_capture_sequence: 0,
            audio_levels: AudioLevels::default(),
            mixer: MixClock::new(Instant::now()),
            mix_levels: Levels::default(),
            remote_audio_levels: Levels::default(),
            monitors: CaptureEngine::list_monitors(),
            selected_monitor: 0,
            capture_intent: false,
            monitor_poll_at: Instant::now(),
            audio_device_ids: CaptureEngine::audio_device_ids(),
            audio_poll_at: Instant::now(),
            capture_stalled: false,
            capture_shared: false,
            shared_imported: false,
            shared_key: None,
            active_shared_slot: None,
            last_shared_sequence: 0,
            shared_texture_ids: Vec::new(),
            capture_fps: 0.0,
            capture_stats_at: Instant::now(),
            capture_stats_sequence: 0,
            gpu: cc.wgpu_render_state.clone(),
            compositor: None,
            program_texture_id: None,
            last_test_pattern_upload: Instant::now(),
            live: None,
            live_status: LiveStatus::default(),
            live_audio: Vec::new(),
            live_dropped_audio_frames: 0,
            live_last_frame_at: Instant::now(),
            live_session_id: None,
            disk_check_at: Instant::now(),
            disk_warned: false,
            live_frame_audio: None,
            host_link: None,
            agent_link: None,
            discovery: None,
            discovered_hosts: Vec::new(),
            discovering: false,
            pending_pair: None,
            host_listen_addr: None,
            host_started_at: Instant::now(),
            host_trusted_peer: false,
            host_rtt_ms: None,
            host_av_skew_us: None,
            host_peer_stats: None,
            host_target_kbps: None,
            remote_frame_size: None,
            remote_sequence: 0,
            link_status: "Belum tersambung".to_owned(),
            agent_link_sas: None,
            agent_rtt_ms: None,
            agent_bitrate_kbps: None,
            agent_fingerprint: None,
            agent_tls_pinned: false,
            last_agent_submit: Instant::now(),
            auto_approve: bootstrap.auto_approve,
            auto_join_discovered: bootstrap.auto_join,
            agent: AgentState::new(bootstrap.agent_code),
            toast: None,
            banner: config_warning
                .map(|message| UiError::new(duocast_core::ErrorCode::ConfigInvalid, message)),
            preview_notice_dismissed: false,
            show_settings: false,
            show_diagnostics: false,
            show_preview: false,
            show_destination_editor: false,
            destination_form: None,
            diagnostics: DiagnosticsState::default(),
            show_about: false,
            screenshot: bootstrap.screenshot,
            screenshot_frames: bootstrap.screenshot_frames.max(1),
            screenshot_requested: false,
            frames_rendered: 0,
            last_update: Instant::now(),
            smoothed_dt: 1.0 / 60.0,
            started_at: Instant::now(),
            is_fullscreen: false,
            ui_scale_applied: 1.0,
            now: 0.0,
        };

        app.reload_scene();
        app.reload_destinations();
        app.refresh_scene_summaries();
        app.init_compositor();
        app.ui_scale_applied = app.config.general.ui_scale;
        cc.egui_ctx.set_zoom_factor(app.ui_scale_applied);
        if bootstrap.open_settings {
            app.open_settings();
        }
        if bootstrap.open_diagnostics {
            app.open_diagnostics();
        }
        if bootstrap.auto_capture {
            app.start_capture();
        }
        if bootstrap.host_pairing {
            app.start_host_pairing();
        }
        if let Some(addr) = bootstrap.join_host {
            app.agent.host_addr = addr;
            app.connect_agent();
        }
        if bootstrap.discover {
            app.start_discovery();
        }
        if bootstrap.auto_live {
            app.config.recording.enabled = true;
            app.go_live();
        }
        app
    }

    pub fn reload_scene(&mut self) {
        let canvas = duocast_core::layout::CanvasSize::new(
            self.config.canvas.width,
            self.config.canvas.height,
        );
        if let Some(db) = &self.db {
            match db.load_scene("default") {
                Ok(Some(mut scene)) => {
                    scene.set_canvas(canvas);
                    self.scene = scene;
                    return;
                }
                Ok(None) => {}
                Err(err) => {
                    self.set_error(UiError::new(
                        duocast_core::ErrorCode::Internal,
                        format!("Scene tidak bisa dimuat: {err}"),
                    ));
                }
            }
        }
        self.scene = Scene::default();
        self.scene.set_canvas(canvas);
    }

    pub fn refresh_scene_summaries(&mut self) {
        if let Some(db) = &self.db {
            match db.list_scenes("default") {
                Ok(scenes) => self.scene_summaries = scenes,
                Err(err) => tracing::warn!(%err, "failed to list scenes"),
            }
        }
    }

    pub fn reload_destinations(&mut self) {
        if let Some(db) = &self.db {
            match db.list_destinations("default") {
                Ok(destinations) => self.destinations = destinations,
                Err(err) => {
                    self.set_error(UiError::new(
                        duocast_core::ErrorCode::Internal,
                        format!("Tujuan RTMP tidak bisa dimuat: {err}"),
                    ));
                }
            }
        }
    }

    pub fn mark_scene_dirty(&mut self) {
        self.scene_dirty = true;
    }

    pub fn mark_config_dirty(&mut self) {
        self.config_dirty = true;
    }

    pub fn toast(&mut self, message: impl Into<String>, kind: ToastKind) {
        self.toast = Some(Toast {
            message: message.into(),
            kind,
            created: Instant::now(),
        });
    }

    pub fn set_error(&mut self, error: UiError) {
        self.banner = Some(error);
    }

    pub fn clear_error(&mut self) {
        self.banner = None;
    }

    pub fn total_upload_kbps(&self) -> u32 {
        self.config
            .total_upload_kbps(self.destinations.iter().filter(|d| d.enabled).count())
    }

    pub fn enabled_output_count(&self) -> usize {
        self.destinations.iter().filter(|d| d.enabled).count()
    }

    /// Start a non-publishing TCP test for one destination. One test per row is
    /// kept; clicking again while it runs is ignored.
    pub fn start_destination_test(&mut self, destination: &Destination) {
        if self
            .destination_tests
            .get(&destination.id)
            .is_some_and(|test| test.receiver.is_some())
        {
            return;
        }
        let url = destination.rtmp_url.clone();
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = sender.send(duocast_output::test_rtmp_endpoint(
                &url,
                Duration::from_secs(3),
            ));
        });
        self.destination_tests.insert(
            destination.id.clone(),
            DestinationTest {
                receiver: Some(receiver),
                result: None,
                started: Instant::now(),
            },
        );
    }

    fn poll_destination_tests(&mut self) {
        let mut finished = Vec::new();
        for (id, test) in &mut self.destination_tests {
            let Some(receiver) = &test.receiver else {
                continue;
            };
            match receiver.try_recv() {
                Ok(result) => {
                    test.result = Some(result.clone());
                    test.receiver = None;
                    finished.push((id.clone(), result));
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    test.receiver = None;
                }
            }
        }
        for (id, result) in finished {
            let name = self
                .destinations
                .iter()
                .find(|destination| destination.id == id)
                .map(|destination| destination.name.clone())
                .unwrap_or_else(|| "Tujuan".to_owned());
            match result {
                Ok(test) => self.toast(
                    format!("{name}: TCP {} ms ({})", test.latency_ms, test.address),
                    ToastKind::Success,
                ),
                Err(error) => {
                    self.toast(format!("{name}: koneksi gagal — {error}"), ToastKind::Error)
                }
            }
        }
    }

    fn poll_disk_warning(&mut self) {
        if self.live.is_none() || !self.config.recording.enabled {
            self.disk_warned = false;
            return;
        }
        if self.disk_check_at.elapsed() < Duration::from_secs(5) {
            return;
        }
        self.disk_check_at = Instant::now();
        let directory = self
            .config
            .recording
            .directory
            .clone()
            .unwrap_or_else(|| self.paths.recordings_dir.clone());
        let Some(free) = free_disk_bytes(&directory) else {
            return;
        };
        let gib = free as f64 / (1024.0 * 1024.0 * 1024.0);
        if free < 500 * 1024 * 1024 {
            if !self.disk_warned {
                self.disk_warned = true;
                self.toast(
                    format!(
                        "Rekaman: sisa disk {gib:.2} GB. Stream tetap jalan; rekaman bisa berhenti."
                    ),
                    ToastKind::Error,
                );
                if let Some(id) = self.live_session_id
                    && let Some(db) = self.db.as_mut()
                {
                    let _ = db.log_event(
                        id,
                        "error",
                        "RECORDING_DISK_LOW",
                        &format!("free {gib:.2} GB"),
                    );
                }
            }
        } else if free < 5 * 1024 * 1024 * 1024 && !self.disk_warned {
            self.disk_warned = true;
            self.toast(
                format!("Rekaman: sisa disk {gib:.1} GB (di bawah 5 GB)."),
                ToastKind::Warning,
            );
        } else if free > 6 * 1024 * 1024 * 1024 {
            self.disk_warned = false;
        }
    }

    pub fn open_settings(&mut self) {
        self.config_edit = Some(self.config.clone());
        self.show_settings = true;
    }

    pub fn open_diagnostics(&mut self) {
        self.diagnostics = DiagnosticsState::collect(&self.paths, self.db.as_ref(), &self.config);
        self.show_diagnostics = true;
    }

    fn init_compositor(&mut self) {
        let Some(gpu) = self.gpu.clone() else {
            tracing::warn!("wgpu render state unavailable; using vector preview");
            return;
        };
        let adapter = gpu.adapter.get_info();
        tracing::info!(
            name = %adapter.name,
            backend = ?adapter.backend,
            device_type = ?adapter.device_type,
            "wgpu adapter selected"
        );
        match Compositor::new(&gpu.device, &gpu.queue, self.scene.canvas) {
            Ok(mut compositor) => {
                compositor.render(&self.scene);
                self.compositor = Some(compositor);
                self.register_program_texture();
                tracing::info!(
                    canvas = ?self.scene.canvas,
                    "wgpu compositor ready"
                );
            }
            Err(error) => {
                tracing::error!(%error, "wgpu compositor unavailable");
                self.set_error(UiError::new(
                    duocast_core::ErrorCode::GpuDeviceLost,
                    format!("Compositor GPU gagal dibuat: {error}"),
                ));
            }
        }
    }

    fn register_program_texture(&mut self) {
        let (Some(gpu), Some(compositor)) = (self.gpu.as_ref(), self.compositor.as_ref()) else {
            return;
        };
        if let Some(old) = self.program_texture_id.take() {
            gpu.renderer.write().free_texture(&old);
        }
        let id = gpu.renderer.write().register_native_texture(
            &gpu.device,
            compositor.program_view(),
            eframe::wgpu::FilterMode::Linear,
        );
        self.program_texture_id = Some(id);
    }

    fn update_compositor(&mut self) {
        self.pump_mixer();
        let configured = duocast_core::layout::CanvasSize::new(
            self.config.canvas.width,
            self.config.canvas.height,
        );
        if self.scene.canvas != configured {
            self.scene.set_canvas(configured);
            self.mark_scene_dirty();
        }
        let canvas = self.scene.canvas;
        let needs_resize = self
            .compositor
            .as_ref()
            .is_some_and(|compositor| compositor.canvas() != canvas);
        if needs_resize {
            if let Some(compositor) = self.compositor.as_mut() {
                compositor.set_canvas(canvas);
            }
            self.register_program_texture();
        }

        let capture_active = self.capture_active();
        let Some(compositor) = self.compositor.as_mut() else {
            return;
        };
        if !capture_active && self.last_test_pattern_upload.elapsed() >= Duration::from_millis(100)
        {
            compositor.update_test_pattern(Duration::from_secs_f64(self.now));
            self.last_test_pattern_upload = Instant::now();
        }
        compositor.render(&self.scene);
        self.pump_live_output();
    }

    /// Drain the clock-paced mixer every UI frame. When Go Live is active the
    /// PCM is kept for the encoder; otherwise it only feeds the meters.
    fn pump_mixer(&mut self) {
        if self.mode != AppMode::Host {
            return;
        }
        self.mixer.tick(Instant::now());
        self.mix_levels = self.mixer.levels();
        let pcm = self.mixer.take_output();
        if pcm.is_empty() || self.live.is_none() {
            return;
        }
        self.live_audio.extend(pcm);
        let limit = duocast_audio::SAMPLE_RATE as usize * duocast_audio::CHANNELS * 2;
        if self.live_audio.len() > limit {
            let excess = self.live_audio.len() - limit;
            self.live_audio.drain(..excess);
            self.live_dropped_audio_frames += (excess / duocast_audio::CHANNELS) as u64;
        }
    }

    /// Read the composed program back once per output frame and hand it to the
    /// fan-out worker together with exactly one frame of mixed stereo audio.
    fn pump_live_output(&mut self) {
        if self.live.is_none() {
            return;
        }
        let fps = self.config.canvas.fps.clamp(1, 60);
        let interval = Duration::from_secs_f64(1.0 / f64::from(fps));
        let now = Instant::now();
        if now.duration_since(self.live_last_frame_at) < interval {
            return;
        }
        self.live_last_frame_at = now;
        let Some(compositor) = self.compositor.as_mut() else {
            return;
        };
        let rgba = match compositor.poll_program_readback() {
            Ok(rgba) => rgba,
            Err(error) => {
                tracing::warn!(%error, "program readback failed; stopping live output");
                self.stop_live();
                self.toast(
                    format!("Readback program gagal, Go Live dihentikan: {error}"),
                    ToastKind::Error,
                );
                return;
            }
        };
        let Some(rgba) = rgba else {
            // No completed frame yet. Keep one readback in flight; the audio
            // for it is captured when the copy is submitted.
            if compositor.begin_program_readback() {
                let target =
                    (duocast_audio::SAMPLE_RATE as usize * duocast_audio::CHANNELS) / fps as usize;
                let mut next = Vec::with_capacity(target);
                let take = self.live_audio.len().min(target);
                next.extend(self.live_audio.drain(..take));
                next.resize(target, 0.0);
                self.live_frame_audio = Some(next);
            }
            return;
        };
        let audio = self.live_frame_audio.take().unwrap_or_default();
        if compositor.begin_program_readback() {
            let target =
                (duocast_audio::SAMPLE_RATE as usize * duocast_audio::CHANNELS) / fps as usize;
            let mut next = Vec::with_capacity(target);
            let take = self.live_audio.len().min(target);
            next.extend(self.live_audio.drain(..take));
            next.resize(target, 0.0);
            self.live_frame_audio = Some(next);
        }
        let result = self
            .live
            .as_ref()
            .map(|live| live.submit(rgba, audio))
            .unwrap_or(SubmitResult::Closed);
        match result {
            SubmitResult::Queued | SubmitResult::Dropped => {}
            SubmitResult::Closed => {
                self.stop_live();
                self.toast(
                    "Worker output berhenti; Go Live dihentikan.",
                    ToastKind::Warning,
                );
            }
        }
    }

    pub fn capture_active(&self) -> bool {
        self.capture.is_some()
    }

    pub fn agent_remote_live(&self) -> bool {
        self.remote_frame_size.is_some()
    }

    pub fn start_host_pairing(&mut self) {
        if self.host_link.is_some() {
            return;
        }
        let bind = duocast_session::DEFAULT_BIND
            .parse()
            .expect("DEFAULT_BIND is valid");
        match HostLink::start(bind) {
            Ok(link) => {
                self.host_link = Some(link);
                self.pending_pair = None;
                self.host_listen_addr = None;
                self.host_started_at = Instant::now();
                self.host_trusted_peer = false;
                self.host_rtt_ms = None;
                self.host_av_skew_us = None;
                self.host_peer_stats = None;
                self.host_target_kbps = None;
                self.link_status = "Menunggu Agent…".to_owned();
                self.toast(
                    "Pairing Host aktif. Bagikan kode ke laptop.",
                    ToastKind::Success,
                );
            }
            Err(error) => {
                self.toast(format!("Pairing gagal: {error}"), ToastKind::Error);
            }
        }
    }

    pub fn stop_host_pairing(&mut self) {
        self.host_link = None;
        self.pending_pair = None;
        self.host_listen_addr = None;
        self.host_trusted_peer = false;
        self.host_rtt_ms = None;
        self.host_av_skew_us = None;
        self.host_peer_stats = None;
        self.host_target_kbps = None;
        self.remote_frame_size = None;
        self.link_status = "Pairing dihentikan".to_owned();
        if let Some(compositor) = self.compositor.as_mut() {
            compositor.reset_agent();
        }
    }

    pub fn approve_pair(&mut self, approved: bool) {
        let Some(pair) = self.pending_pair.take() else {
            return;
        };
        if let Some(link) = self.host_link.as_ref() {
            link.approve(pair.id, approved);
        }
        self.toast(
            if approved {
                format!("{} disetujui.", pair.device)
            } else {
                format!("{} ditolak.", pair.device)
            },
            if approved {
                ToastKind::Success
            } else {
                ToastKind::Warning
            },
        );
    }

    pub fn start_discovery(&mut self) {
        if self.discovering {
            return;
        }
        match Discovery::start(Duration::from_secs(2)) {
            Ok(discovery) => {
                self.discovery = Some(discovery);
                self.discovering = true;
                self.discovered_hosts.clear();
                self.link_status = "Mencari Host di LAN…".to_owned();
            }
            Err(error) => {
                self.toast(format!("Discovery gagal: {error}"), ToastKind::Error);
            }
        }
    }

    pub fn select_discovered(&mut self, host: &DiscoveredHost) {
        self.agent.host_addr = host.addr.to_string();
        self.agent.host_room = Some(host.room_id.clone());
        self.link_status = format!("Host ditemukan: {}", host.addr);
    }

    pub fn connect_agent(&mut self) {
        if self.agent_link.is_some() {
            return;
        }
        let Some(code) = normalize_pair_code(&self.agent.code) else {
            self.toast("Kode pairing harus 6 digit.", ToastKind::Warning);
            return;
        };
        let Some(addr) = parse_host_addr(&self.agent.host_addr) else {
            self.toast(
                "Alamat Host tidak valid. Contoh: 192.168.1.10:47800",
                ToastKind::Warning,
            );
            return;
        };
        let device = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "Laptop".to_owned());
        let room_id = self.agent.host_room.clone().unwrap_or_default();
        let device_id = addr.to_string();
        let pinned_cert =
            self.db
                .as_ref()
                .and_then(|db| match db.trusted_fingerprint(&device_id) {
                    Ok(pin) => pin,
                    Err(error) => {
                        tracing::warn!(%error, "failed to load trusted fingerprint");
                        None
                    }
                });
        match AgentLink::connect_with_pin(addr, room_id, code, device, pinned_cert) {
            Ok(link) => {
                self.agent_link = Some(link);
                self.agent_link_sas = None;
                self.agent_rtt_ms = None;
                self.agent_bitrate_kbps = None;
                self.agent_fingerprint = None;
                self.agent_tls_pinned = false;
                self.link_status = format!("Menyambung ke {addr}…");
                self.toast("Mencari Host di jaringan…", ToastKind::Info);
                // The Agent sends H.264 preview frames, so it needs the CPU
                // capture path. Restart if it was using the shared GPU path.
                if self.capture_shared {
                    self.stop_capture();
                    self.start_capture();
                }
            }
            Err(error) => {
                self.toast(format!("Gagal menyambung: {error}"), ToastKind::Error);
            }
        }
    }

    pub fn disconnect_agent(&mut self) {
        self.agent_link = None;
        self.agent_link_sas = None;
        self.agent_rtt_ms = None;
        self.agent_bitrate_kbps = None;
        self.agent_fingerprint = None;
        self.agent_tls_pinned = false;
        self.link_status = "Terputus".to_owned();
    }

    fn apply_due_remote_frame(&mut self) {
        let Some(frame) = self.host_link.as_ref().and_then(|link| link.take_frame()) else {
            return;
        };
        if let Some(compositor) = self.compositor.as_mut() {
            compositor.update_agent_frame(frame.width, frame.height, &frame.rgba);
        }
        self.remote_frame_size = Some((frame.width, frame.height));
        self.remote_sequence = frame.sequence;
        self.link_status = format!(
            "Agent live · {}×{} · {}",
            frame.width,
            frame.height,
            format_frame_size(frame.bytes)
        );
        tracing::debug!(
            sequence = frame.sequence,
            width = frame.width,
            height = frame.height,
            "remote frame applied"
        );
    }

    fn sync_links(&mut self) {
        self.apply_due_remote_frame();
        self.remote_audio_levels = self
            .host_link
            .as_ref()
            .map(|link| link.audio_level())
            .unwrap_or_default();
        self.host_av_skew_us = self.host_link.as_ref().and_then(|link| link.av_skew_us());
        if self.host_link.is_some()
            && !self.host_trusted_peer
            && self.host_started_at.elapsed() >= duocast_session::PAIRING_TTL
        {
            self.stop_host_pairing();
            self.toast(
                "Kode pairing kedaluwarsa. Mulai pairing lagi untuk kode baru.",
                ToastKind::Warning,
            );
        }

        let discovered = self
            .discovery
            .as_ref()
            .and_then(|discovery| discovery.try_results());
        if let Some(hosts) = discovered {
            self.discovered_hosts = hosts;
            self.discovering = false;
            self.discovery = None;
            self.link_status = if self.discovered_hosts.is_empty() {
                "Tidak ada Host ditemukan di LAN".to_owned()
            } else {
                format!("{} Host ditemukan di LAN", self.discovered_hosts.len())
            };
            if self.auto_join_discovered
                && self.agent_link.is_none()
                && self.agent.code_is_valid()
                && let Some(host) = self.discovered_hosts.first().cloned()
            {
                self.select_discovered(&host);
                self.connect_agent();
            }
        }

        let host_events: Vec<HostEvent> = self
            .host_link
            .as_ref()
            .map(|link| std::iter::from_fn(|| link.try_event()).collect())
            .unwrap_or_default();
        for event in host_events {
            match event {
                HostEvent::Listening { addr } => {
                    self.host_listen_addr = Some(addr.to_string());
                    self.link_status = format!("Mendengarkan di {addr}");
                }
                HostEvent::PairRequest {
                    id,
                    device,
                    platform,
                    remote,
                    sas,
                } => {
                    self.link_status = format!("{device} meminta izin");
                    self.pending_pair = Some(PendingPair {
                        id,
                        device,
                        platform,
                        remote,
                        sas,
                    });
                    if self.auto_approve {
                        self.approve_pair(true);
                    }
                }
                HostEvent::Ready {
                    device,
                    sas,
                    resumed,
                } => {
                    self.host_trusted_peer = true;
                    self.link_status = if resumed {
                        format!("{device} tersambung ulang · SAS {sas}")
                    } else {
                        format!("{device} tersambung · SAS {sas}")
                    };
                    self.toast(
                        if resumed {
                            format!("{device} tersambung ulang (trusted).")
                        } else {
                            format!("{device} tersambung. SAS {sas}.")
                        },
                        ToastKind::Success,
                    );
                }
                HostEvent::Frame { .. } => {
                    // Frames are applied by apply_due_remote_frame once their
                    // 60 ms presentation delay has elapsed.
                }
                HostEvent::Latency { rtt_ms } => {
                    self.host_rtt_ms = Some(rtt_ms);
                }
                HostEvent::PeerStats { bitrate_kbps, fps } => {
                    self.host_peer_stats = Some((bitrate_kbps, fps));
                }
                HostEvent::TargetBitrate { bitrate_kbps } => {
                    self.host_target_kbps = Some(bitrate_kbps);
                }
                HostEvent::Disconnected { reason } => {
                    self.link_status = format!("Agent terputus: {reason}");
                    self.remote_frame_size = None;
                    self.host_rtt_ms = None;
                    self.host_av_skew_us = None;
                    self.host_peer_stats = None;
                    self.host_target_kbps = None;
                    if let Some(compositor) = self.compositor.as_mut() {
                        compositor.reset_agent();
                    }
                    self.toast("Agent terputus dari Host.", ToastKind::Warning);
                }
                HostEvent::Error(error) => {
                    tracing::warn!(%error, "host link error");
                    self.link_status = error.clone();
                }
            }
        }

        let agent_events: Vec<AgentEvent> = self
            .agent_link
            .as_ref()
            .map(|link| std::iter::from_fn(|| link.try_event()).collect())
            .unwrap_or_default();
        let mut drop_agent_link = false;
        for event in agent_events {
            match event {
                AgentEvent::Connected {
                    sas,
                    remote,
                    host_name,
                    resumed,
                    fingerprint,
                    tls_pinned,
                } => {
                    if let Some(cert) = fingerprint.as_deref()
                        && let Some(db) = self.db.as_mut()
                    {
                        let name = if host_name.is_empty() {
                            remote.as_str()
                        } else {
                            host_name.as_str()
                        };
                        if let Err(error) = db.trust_device(&remote, name, "host", cert) {
                            tracing::warn!(%error, "failed to persist trusted host");
                        }
                    }
                    self.agent_link_sas = Some(sas.clone());
                    self.agent_fingerprint = fingerprint;
                    self.agent_tls_pinned = tls_pinned;
                    self.link_status = if resumed {
                        format!("Tersambung ulang ke {remote} · SAS {sas}")
                    } else {
                        format!("Tersambung ke {remote} · SAS {sas}")
                    };
                    self.toast(
                        if resumed {
                            "Tersambung ulang ke Host (trusted).".to_owned()
                        } else {
                            format!("Tersambung ke Host. SAS {sas}.")
                        },
                        ToastKind::Success,
                    );
                }
                AgentEvent::FrameSent {
                    width,
                    height,
                    bytes,
                    keyframe,
                    ..
                } => {
                    self.link_status = format!(
                        "Mengirim {width}×{height} · {}{}",
                        format_frame_size(bytes),
                        if keyframe { " · IDR" } else { "" }
                    );
                }
                AgentEvent::KeyframeRequested { reason } => {
                    self.link_status = format!("Keyframe diminta: {reason}");
                }
                AgentEvent::CertificateChanged => {
                    self.agent_fingerprint = None;
                    self.agent_tls_pinned = false;
                    self.agent_bitrate_kbps = None;
                    self.link_status = "Sertifikat Host berubah; minta approval baru.".to_owned();
                    self.toast(
                        "Sertifikat Host berubah. Setujui pairing baru setelah verifikasi SAS.",
                        ToastKind::Warning,
                    );
                }
                AgentEvent::BitrateChanged { bitrate_kbps } => {
                    self.agent_bitrate_kbps = Some(bitrate_kbps);
                }
                AgentEvent::Latency { rtt_ms } => {
                    self.agent_rtt_ms = Some(rtt_ms);
                }
                AgentEvent::Reconnecting { attempt, delay_ms } => {
                    self.agent_link_sas = None;
                    self.agent_rtt_ms = None;
                    self.agent_bitrate_kbps = None;
                    self.link_status =
                        format!("Menyambung ulang (percobaan {attempt}, {delay_ms} ms)…");
                }
                AgentEvent::Disconnected { reason } => {
                    self.agent_link_sas = None;
                    self.agent_rtt_ms = None;
                    self.agent_bitrate_kbps = None;
                    self.link_status = format!("Host terputus: {reason} — mencoba lagi…");
                    self.toast(
                        "Koneksi ke Host terputus; mencoba lagi.",
                        ToastKind::Warning,
                    );
                }
                AgentEvent::Error(error) => {
                    self.link_status = error.clone();
                    self.toast(format!("Link Agent: {error}"), ToastKind::Error);
                    drop_agent_link = true;
                }
            }
        }
        if drop_agent_link {
            self.agent_link = None;
            self.agent_link_sas = None;
            self.agent_rtt_ms = None;
            self.agent_bitrate_kbps = None;
            self.agent_fingerprint = None;
            self.agent_tls_pinned = false;
        }
    }

    pub fn start_capture(&mut self) {
        self.start_capture_mode(true);
    }

    fn start_capture_mode(&mut self, allow_shared: bool) {
        self.stop_capture_inner(false);
        self.capture_intent = true;
        if self.monitors.is_empty() {
            self.set_error(UiError::new(
                duocast_core::ErrorCode::CaptureUnsupported,
                "Tidak ada monitor yang bisa ditangkap.",
            ));
            return;
        }
        let force_cpu = std::env::var_os("DUOCAST_FORCE_CPU_CAPTURE").is_some();
        let use_shared = allow_shared
            && self.mode == AppMode::Host
            && !force_cpu
            && self
                .compositor
                .as_ref()
                .is_some_and(|compositor| compositor.supports_shared_host_texture());
        let started = if use_shared {
            CaptureEngine::start_shared(self.selected_monitor, true, true)
        } else {
            CaptureEngine::start(self.selected_monitor, true, true)
        };
        match started {
            Ok(engine) => {
                self.capture = Some(engine);
                self.capture_texture = None;
                self.capture_frame_size = None;
                self.last_capture_sequence = 0;
                self.capture_stalled = false;
                self.capture_shared = use_shared;
                self.shared_imported = false;
                self.shared_key = None;
                self.active_shared_slot = None;
                self.last_shared_sequence = 0;
                self.capture_fps = 0.0;
                self.capture_stats_at = Instant::now();
                self.capture_stats_sequence = 0;
                self.toast(
                    if use_shared {
                        "Capture layar dimulai (GPU shared texture). Cek preview dan meter audio."
                    } else {
                        "Capture layar dimulai. Cek preview dan meter audio."
                    },
                    ToastKind::Success,
                );
            }
            Err(error) => {
                self.capture_intent = false;
                self.set_error(UiError::new(error.code, error.message));
            }
        }
    }

    pub fn stop_capture(&mut self) {
        self.capture_intent = false;
        self.stop_capture_inner(true);
    }

    fn stop_capture_inner(&mut self, notify: bool) {
        self.free_shared_views();
        if let Some(compositor) = self.compositor.as_mut() {
            compositor.clear_shared_host();
        }
        if let Some(mut engine) = self.capture.take() {
            engine.stop();
            if notify {
                self.toast("Capture layar dihentikan.", ToastKind::Info);
            }
        }
        self.capture_texture = None;
        self.capture_frame_size = None;
        self.last_capture_sequence = 0;
        self.capture_stalled = false;
        self.capture_shared = false;
        self.shared_imported = false;
        self.shared_key = None;
        self.active_shared_slot = None;
        self.last_shared_sequence = 0;
        self.capture_fps = 0.0;
        self.capture_stats_at = Instant::now();
        self.capture_stats_sequence = 0;
        self.audio_levels = AudioLevels::default();
    }

    fn free_shared_views(&mut self) {
        let ids = std::mem::take(&mut self.shared_texture_ids);
        if let Some(gpu) = self.gpu.as_ref() {
            for id in ids {
                gpu.renderer.write().free_texture(&id);
            }
        }
    }

    fn register_shared_views(&mut self, slots: usize) {
        self.free_shared_views();
        let (Some(gpu), Some(compositor)) = (self.gpu.as_ref(), self.compositor.as_ref()) else {
            return;
        };
        let mut ids = Vec::with_capacity(slots);
        for slot in 0..slots {
            if let Some(view) = compositor.shared_host_view(slot) {
                ids.push(gpu.renderer.write().register_native_texture(
                    &gpu.device,
                    view,
                    eframe::wgpu::FilterMode::Linear,
                ));
            }
        }
        self.shared_texture_ids = ids;
    }

    pub fn shared_source_texture(&self) -> Option<egui::TextureId> {
        self.active_shared_slot
            .and_then(|slot| self.shared_texture_ids.get(slot).copied())
    }

    fn poll_audio_devices(&mut self) {
        if !self.capture_intent || Instant::now() < self.audio_poll_at {
            return;
        }
        self.audio_poll_at = Instant::now() + Duration::from_secs(2);
        let ids = CaptureEngine::audio_device_ids();
        if ids == self.audio_device_ids {
            return;
        }
        self.audio_device_ids = ids;
        if let Some(engine) = self.capture.as_mut() {
            engine.restart_audio(true, true);
            self.toast(
                "Perangkat audio default berubah; capture audio di-restart.",
                ToastKind::Info,
            );
        }
    }

    fn poll_monitors(&mut self) {
        if !self.capture_intent || Instant::now() < self.monitor_poll_at {
            return;
        }
        self.monitor_poll_at = Instant::now() + Duration::from_secs(2);
        let selected_name = self
            .monitors
            .get(self.selected_monitor)
            .map(|m| m.name.clone());
        self.monitors = CaptureEngine::list_monitors();
        if self.monitors.is_empty() {
            if self.capture.is_some() {
                self.stop_capture_inner(false);
                self.capture_intent = true;
                self.toast(
                    "Semua monitor terlepas; menunggu monitor kembali.",
                    ToastKind::Warning,
                );
            }
            return;
        }
        let selected_gone = selected_name
            .as_deref()
            .is_some_and(|name| !self.monitors.iter().any(|monitor| monitor.name == name));
        let Some(index) = resolve_monitor(&self.monitors, selected_name.as_deref()) else {
            return;
        };
        self.selected_monitor = index;
        if selected_gone {
            let target = self.monitors[index].name.clone();
            if self.capture.is_some() {
                self.stop_capture_inner(false);
                self.capture_intent = true;
            }
            self.start_capture_mode(true);
            self.toast(
                format!(
                    "Monitor {} dilepas; pindah ke {target}.",
                    selected_name.as_deref().unwrap_or("?")
                ),
                ToastKind::Warning,
            );
            return;
        }
        if self.capture.is_none() {
            self.start_capture_mode(true);
            self.toast(
                format!(
                    "Capture dipulihkan di {}.",
                    self.monitors[self.selected_monitor].name
                ),
                ToastKind::Success,
            );
        }
    }

    fn sync_capture(&mut self, ctx: &egui::Context) {
        let Some(engine) = self.capture.as_ref() else {
            return;
        };
        let status = engine.status();
        let levels = engine.audio_levels();
        let frame = engine.latest_frame();
        let monitor_name = engine.monitor().name.clone();
        let shared = engine.is_shared();
        let shared_textures = engine.shared_textures();
        let shared_frame = engine.latest_shared_frame();
        let slot_flags = engine.shared_slot_flags();
        self.audio_levels = levels;

        let mic_pcm = engine.take_audio_pcm(AudioKind::Mic);
        let system_pcm = engine.take_audio_pcm(AudioKind::System);
        if self.mode == AppMode::Agent {
            if let Some(link) = self.agent_link.as_ref()
                && self.agent_link_sas.is_some()
            {
                link.submit_audio(system_pcm);
            }
        } else {
            let remote = self
                .host_link
                .as_ref()
                .map(|link| link.take_audio_pcm())
                .unwrap_or_default();
            self.mixer.set_configs(
                duocast_audio::ChannelConfig::new(
                    self.config.audio.mic_gain_db,
                    self.config.audio.mic_muted,
                ),
                duocast_audio::ChannelConfig::new(
                    self.config.audio.pc_gain_db,
                    self.config.audio.pc_muted,
                ),
                duocast_audio::ChannelConfig::new(
                    self.config.audio.laptop_gain_db,
                    self.config.audio.laptop_muted,
                ),
            );
            self.mixer.push_mic(&mic_pcm);
            self.mixer.push_pc(&system_pcm);
            self.mixer.push_laptop(&remote);
        }

        match status {
            CaptureStatus::Error { code, message } => {
                self.capture.take();
                self.capture_texture = None;
                self.capture_frame_size = None;
                self.set_error(UiError::new(code, message));
                return;
            }
            CaptureStatus::Stalled => {
                if !self.capture_stalled {
                    self.capture_stalled = true;
                    tracing::warn!(monitor = %monitor_name, "capture stalled");
                }
                return;
            }
            CaptureStatus::Stopped => {
                self.capture.take();
                self.capture_texture = None;
                self.capture_frame_size = None;
                self.toast("Capture layar berhenti.", ToastKind::Warning);
                return;
            }
            CaptureStatus::Starting | CaptureStatus::Running => {
                self.capture_stalled = false;
            }
        }

        if shared {
            self.sync_shared_capture(shared_textures, shared_frame, slot_flags);
            return;
        }

        let Some(frame) = frame else {
            return;
        };
        if frame.sequence == self.last_capture_sequence {
            return;
        }
        let expected = frame.width as usize * frame.height as usize * 4;
        if frame.rgba.len() != expected {
            tracing::warn!(
                actual = frame.rgba.len(),
                expected,
                "capture frame size mismatch"
            );
            return;
        }
        let image = egui::ColorImage::from_rgba_unmultiplied(
            [frame.width as usize, frame.height as usize],
            &frame.rgba,
        );
        match &mut self.capture_texture {
            Some(texture) => texture.set(image, egui::TextureOptions::LINEAR),
            None => {
                self.capture_texture =
                    Some(ctx.load_texture("duocast-capture", image, egui::TextureOptions::LINEAR));
            }
        }
        self.capture_frame_size = Some((frame.width, frame.height));
        if let Some(compositor) = self.compositor.as_mut() {
            compositor.update_host_frame(frame.width, frame.height, &frame.rgba);
        }
        if let Some(link) = self.agent_link.as_ref()
            && self.agent_link_sas.is_some()
            && self.last_agent_submit.elapsed() >= Duration::from_millis(66)
        {
            link.submit_frame(frame.width, frame.height, frame.rgba.clone());
            self.last_agent_submit = Instant::now();
        }
        self.last_capture_sequence = frame.sequence;
        self.update_capture_rate(frame.sequence, "cpu");
    }

    fn update_capture_rate(&mut self, sequence: u64, mode: &'static str) {
        let elapsed = self.capture_stats_at.elapsed();
        if elapsed < Duration::from_secs(2) {
            return;
        }
        let frames = sequence.saturating_sub(self.capture_stats_sequence);
        self.capture_fps = frames as f32 / elapsed.as_secs_f32();
        tracing::info!(fps = self.capture_fps, sequence, mode, "capture rate");
        self.capture_stats_at = Instant::now();
        self.capture_stats_sequence = sequence;
    }

    fn sync_shared_capture(
        &mut self,
        textures: Vec<SharedTextureInfo>,
        frame: Option<SharedFrame>,
        slot_flags: Arc<Vec<std::sync::atomic::AtomicBool>>,
    ) {
        if textures.is_empty() {
            return;
        }
        let key = textures
            .first()
            .map(|info| (info.handle, info.width, info.height));
        if !self.shared_imported || self.shared_key != key {
            let Some(compositor) = self.compositor.as_mut() else {
                return;
            };
            let gpu_textures: Vec<duocast_compositor::SharedHostTexture> = textures
                .iter()
                .map(|info| duocast_compositor::SharedHostTexture {
                    handle: info.handle,
                    width: info.width,
                    height: info.height,
                })
                .collect();
            let result = compositor.import_shared_host(&gpu_textures);
            match result {
                Ok(()) => {
                    self.shared_imported = true;
                    self.shared_key = key;
                    self.active_shared_slot = None;
                    self.last_shared_sequence = 0;
                    self.capture_frame_size =
                        textures.first().map(|info| (info.width, info.height));
                    self.register_shared_views(textures.len());
                    tracing::info!(
                        slots = textures.len(),
                        width = textures[0].width,
                        height = textures[0].height,
                        "shared capture textures imported into wgpu"
                    );
                }
                Err(error) => {
                    tracing::warn!(%error, "shared capture import failed; using CPU preview");
                    self.stop_capture();
                    self.start_capture_mode(false);
                    return;
                }
            }
        }

        let Some(frame) = frame else {
            return;
        };
        if !self.shared_imported || frame.sequence == self.last_shared_sequence {
            return;
        }
        let previous = self.active_shared_slot.replace(frame.slot);
        if let Some(compositor) = self.compositor.as_mut() {
            compositor.select_shared_host(frame.slot);
        }
        self.last_shared_sequence = frame.sequence;
        if let Some((width, height)) = textures
            .get(frame.slot)
            .map(|info| (info.width, info.height))
        {
            self.capture_frame_size = Some((width, height));
        }

        self.update_capture_rate(frame.sequence, "shared");

        // The previous slot is free once the compositor render that sampled it
        // has finished on the GPU. Until then the capture thread leaves it alone.
        if let (Some(previous), Some(gpu)) = (
            previous.filter(|slot| *slot != frame.slot),
            self.gpu.as_ref(),
        ) {
            gpu.queue.on_submitted_work_done(move || {
                if let Some(flag) = slot_flags.get(previous) {
                    flag.store(true, std::sync::atomic::Ordering::Release);
                }
            });
        }
    }

    pub fn open_destination_editor(&mut self, destination: Option<&Destination>) {
        self.destination_form = Some(match destination {
            Some(dest) => DestinationForm::edit(dest, &self.secrets),
            None => DestinationForm::new(self.destinations.len()),
        });
        self.show_destination_editor = true;
    }

    fn tick(&mut self, ctx: &egui::Context) {
        let now = Instant::now();
        let dt = now.duration_since(self.last_update).as_secs_f32();
        self.last_update = now;
        if dt > 0.0 && dt < 1.0 {
            self.smoothed_dt = self.smoothed_dt * 0.9 + dt * 0.1;
        }
        self.now = ctx.input(|i| i.time);
    }

    pub fn ui_fps(&self) -> f32 {
        (1.0 / self.smoothed_dt).clamp(0.0, 240.0)
    }

    fn go_live(&mut self) {
        if self.live.is_some() {
            self.stop_live();
            return;
        }
        if self.enabled_output_count() == 0 && !self.config.recording.enabled {
            self.toast(
                "Tambahkan minimal satu tujuan RTMP aktif atau aktifkan rekaman.",
                ToastKind::Warning,
            );
            return;
        }

        let mut endpoints = Vec::new();
        let mut notes = Vec::new();
        for destination in self
            .destinations
            .iter()
            .filter(|destination| destination.enabled)
        {
            match self.secrets.get_stream_key("default", &destination.id) {
                Ok(Some(key)) if !key.trim().is_empty() => endpoints.push(LiveEndpoint::rtmp(
                    destination.name.clone(),
                    rtmp_url_with_key(&destination.rtmp_url, key.trim()),
                )),
                Ok(_) => notes.push(format!("{}: stream key kosong", destination.name)),
                Err(error) => notes.push(format!("{}: {error}", destination.name)),
            }
        }

        if self.config.recording.enabled {
            let directory = self
                .config
                .recording
                .directory
                .clone()
                .unwrap_or_else(|| self.paths.recordings_dir.clone());
            if let Err(error) = std::fs::create_dir_all(&directory) {
                self.toast(
                    format!("Folder rekaman gagal dibuat: {error}"),
                    ToastKind::Error,
                );
                return;
            }
            let mut allowed = true;
            if let Some(free) = free_disk_bytes(&directory) {
                let gib = free as f64 / (1024.0 * 1024.0 * 1024.0);
                if free < 500 * 1024 * 1024 {
                    notes.push(format!(
                        "rekaman dilewati: sisa disk {gib:.2} GB (minimum 500 MB)"
                    ));
                    allowed = false;
                } else if free < 5 * 1024 * 1024 * 1024 {
                    notes.push(format!("sisa disk {gib:.1} GB"));
                }
            }
            if allowed {
                let extension = match self.config.recording.format {
                    duocast_core::config::RecordingFormat::Mkv => "mkv",
                    duocast_core::config::RecordingFormat::Mp4 => "mp4",
                };
                let stamp = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|duration| duration.as_secs())
                    .unwrap_or(0);
                let path = directory.join(format!("duocast-{stamp}.{extension}"));
                notes.push(format!("rekaman {}", path.display()));
                endpoints.push(LiveEndpoint::recording("Rekaman", path));
            }
        }

        if endpoints.is_empty() {
            self.toast(
                format!("Tidak ada output yang bisa dimulai. {}", notes.join("; ")),
                ToastKind::Error,
            );
            return;
        }

        let video = VideoSettings {
            width: self.config.canvas.width,
            height: self.config.canvas.height,
            fps: self.config.canvas.fps.clamp(1, 60),
            bitrate_kbps: self.config.canvas.bitrate_kbps,
        };
        match LiveSession::start(endpoints, video, AudioSettings::default()) {
            Ok(session) => {
                self.live_status = session.status();
                self.live = Some(session);
                self.live_audio.clear();
                self.live_dropped_audio_frames = 0;
                self.live_last_frame_at = Instant::now();
                self.live_frame_audio = None;
                if let Some(db) = self.db.as_mut() {
                    match db.start_session("default") {
                        Ok(id) => self.live_session_id = Some(id),
                        Err(error) => tracing::warn!(%error, "session history unavailable"),
                    }
                }
                let count = self.live_status.outputs.len();
                let mode = if self.live_status.shared {
                    "satu encode, tee ke semua output"
                } else {
                    "encoder terpisah per output"
                };
                let mut message = format!("Go Live: {count} output ({mode}).");
                if !self.capture_active() {
                    message.push_str(" Capture belum aktif; test pattern yang dikirim.");
                }
                if !notes.is_empty() {
                    message.push_str(&format!(" Catatan: {}.", notes.join("; ")));
                }
                self.toast(message, ToastKind::Success);
            }
            Err(error) => {
                self.toast(format!("Go Live gagal: {error}"), ToastKind::Error);
            }
        }
    }

    fn stop_live(&mut self) {
        let Some(session) = self.live.take() else {
            return;
        };
        let status = session.stop();
        let bitrate = self.config.canvas.bitrate_kbps;
        let dropped = status.frames_dropped + self.live_dropped_audio_frames;
        if let Some(id) = self.live_session_id.take()
            && let Some(db) = self.db.as_mut()
        {
            let elapsed = status.elapsed();
            let duration = elapsed.as_secs() as i64;
            let avg_fps = if elapsed.as_secs_f64() > 0.0 {
                status.frames_submitted as f32 / elapsed.as_secs_f64() as f32
            } else {
                0.0
            };
            let errors = status
                .outputs
                .iter()
                .filter(|output| output.last_error.is_some())
                .count() as u32;
            if let Err(error) = db.finish_session(id, duration, avg_fps, bitrate, dropped, errors) {
                tracing::warn!(%error, "session history update failed");
            }
            for output in &status.outputs {
                if let Some(error) = &output.last_error {
                    let _ = db.log_event(
                        id,
                        "error",
                        "OUTPUT_ERROR",
                        &format!("{}: {error}", output.label),
                    );
                }
            }
        }
        self.live_status = status;
        self.live_audio.clear();
        self.live_dropped_audio_frames = 0;
        self.live_frame_audio = None;
        self.toast("Go Live dihentikan.", ToastKind::Info);
    }

    fn poll_live_status(&mut self) {
        if let Some(session) = &self.live {
            let status = session.status();
            let all_fatal =
                !status.outputs.is_empty() && status.outputs.iter().all(|output| output.fatal);
            self.live_status = status;
            if all_fatal {
                let error = self
                    .live_status
                    .outputs
                    .iter()
                    .find_map(|output| output.last_error.clone())
                    .unwrap_or_else(|| "semua output gagal".to_owned());
                self.stop_live();
                self.toast(format!("Go Live berhenti: {error}"), ToastKind::Error);
            }
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        use egui::{Key, KeyboardShortcut, Modifiers};

        if ctx.input_mut(|i| {
            i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::Enter))
        }) {
            self.go_live();
        }
        if ctx.input_mut(|i| {
            i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::Comma))
        }) {
            self.open_settings();
        }
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            if self.show_destination_editor {
                self.show_destination_editor = false;
                self.destination_form = None;
            } else if self.show_preview {
                self.show_preview = false;
            } else if self.show_diagnostics {
                self.show_diagnostics = false;
            } else if self.show_settings {
                self.show_settings = false;
                self.config_edit = None;
            }
        }
        if ctx.input(|i| i.key_pressed(Key::F9)) {
            self.config.audio.mic_muted = !self.config.audio.mic_muted;
            self.mark_config_dirty();
        }
        if ctx.input(|i| i.key_pressed(Key::F10)) {
            self.config.audio.pc_muted = !self.config.audio.pc_muted;
            self.mark_config_dirty();
        }
        if ctx.input(|i| i.key_pressed(Key::F11)) {
            if !self.mode.eq(&AppMode::Agent) {
                self.is_fullscreen = !self.is_fullscreen;
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.is_fullscreen));
            } else {
                self.config.audio.laptop_muted = !self.config.audio.laptop_muted;
                self.mark_config_dirty();
            }
        }

        if self.screen == Screen::Host {
            for (key, preset) in [
                (Key::Num1, duocast_core::layout::LayoutPreset::SideBySide),
                (Key::Num2, duocast_core::layout::LayoutPreset::Pip),
                (Key::Num3, duocast_core::layout::LayoutPreset::FocusHost),
                (Key::Num4, duocast_core::layout::LayoutPreset::FocusLaptop),
                (Key::Num5, duocast_core::layout::LayoutPreset::Stack),
            ] {
                if ctx.input(|i| i.key_pressed(key)) && !ctx.input(|i| i.modifiers.command) {
                    self.scene.apply_preset(preset);
                    self.mark_scene_dirty();
                }
            }
            if let Some(index) = self.canvas.selected {
                let step = if ctx.input(|i| i.modifiers.shift) {
                    10
                } else {
                    1
                };
                let mut moved = false;
                if ctx.input(|i| i.key_pressed(Key::ArrowLeft))
                    && let Some(item) = self.scene.items.get_mut(index)
                {
                    item.move_by(-step, 0, self.scene.canvas, true);
                    moved = true;
                }
                if ctx.input(|i| i.key_pressed(Key::ArrowRight))
                    && let Some(item) = self.scene.items.get_mut(index)
                {
                    item.move_by(step, 0, self.scene.canvas, true);
                    moved = true;
                }
                if ctx.input(|i| i.key_pressed(Key::ArrowUp))
                    && let Some(item) = self.scene.items.get_mut(index)
                {
                    item.move_by(0, -step, self.scene.canvas, true);
                    moved = true;
                }
                if ctx.input(|i| i.key_pressed(Key::ArrowDown))
                    && let Some(item) = self.scene.items.get_mut(index)
                {
                    item.move_by(0, step, self.scene.canvas, true);
                    moved = true;
                }
                if moved {
                    self.mark_scene_dirty();
                }
            }
        }
    }

    fn top_bar(&mut self, root: &mut egui::Ui) {
        egui::Panel::top("top_bar")
            .exact_size(52.0)
            .resizable(false)
            .frame(
                egui::Frame::NONE
                    .fill(theme::PANEL)
                    .stroke(egui::Stroke::new(1.0, theme::LINE))
                    .inner_margin(egui::Margin::symmetric(14, 0)),
            )
            .show(root, |ui| {
                ui.horizontal_centered(|ui| {
                    widgets::logo(ui, 26.0);
                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new("DuoCast")
                            .font(egui::FontId::new(
                                15.0,
                                egui::FontFamily::Name(theme::FAMILY_BOLD.into()),
                            ))
                            .color(theme::TEXT),
                    );
                    theme::chip(ui, "H.264 · FASE 6", theme::ACCENT, theme::ACCENT_SOFT);
                    ui.add_space(18.0);

                    if widgets::mode_switch(ui, &mut self.mode) {
                        self.screen = match self.mode {
                            AppMode::Host => Screen::Host,
                            AppMode::Agent => Screen::Agent,
                        };
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let live_active = self.live.is_some();
                        let live = ui
                            .add(theme::live_button(if live_active {
                                "Stop"
                            } else {
                                "Go Live"
                            }))
                            .on_hover_text(if live_active {
                                "Hentikan RTMP dan finalisasi rekaman"
                            } else {
                                "Encode program H.264 + AAC ke semua output aktif"
                            });
                        if live.clicked() {
                            if live_active {
                                self.stop_live();
                            } else {
                                self.go_live();
                            }
                        }
                        if live_active {
                            let elapsed = self.live_status.elapsed().as_secs();
                            let label = format!(
                                "LIVE {:02}:{:02} · {}/{}",
                                elapsed / 60,
                                elapsed % 60,
                                self.live_status.live_outputs(),
                                self.live_status.outputs.len()
                            );
                            theme::chip(ui, &label, theme::LIVE, theme::PANEL_2);
                            ui.add_space(6.0);
                        }
                        if ui.add(theme::ghost_button("Preview")).clicked() {
                            self.show_preview = true;
                        }
                        if ui
                            .add(
                                egui::Button::new(theme::small("Diagnostik"))
                                    .fill(theme::PANEL)
                                    .stroke(egui::Stroke::NONE),
                            )
                            .clicked()
                        {
                            self.open_diagnostics();
                        }
                        if ui
                            .add(
                                egui::Button::new(theme::small("Pengaturan"))
                                    .fill(theme::PANEL)
                                    .stroke(egui::Stroke::NONE),
                            )
                            .clicked()
                        {
                            self.open_settings();
                        }
                        if self.screen != Screen::RoleSelect
                            && ui
                                .add(
                                    egui::Button::new(theme::small("Ganti peran"))
                                        .fill(theme::PANEL)
                                        .stroke(egui::Stroke::NONE),
                                )
                                .clicked()
                        {
                            self.screen = Screen::RoleSelect;
                        }
                    });
                });
            });
    }

    fn status_bar(&mut self, root: &mut egui::Ui) {
        egui::Panel::bottom("status_bar")
            .exact_size(28.0)
            .resizable(false)
            .frame(
                egui::Frame::NONE
                    .fill(theme::PANEL)
                    .stroke(egui::Stroke::new(1.0, theme::LINE))
                    .inner_margin(egui::Margin::symmetric(12, 0)),
            )
            .show(root, |ui| {
                ui.horizontal_centered(|ui| {
                    let live = self.live.is_some();
                    theme::status_dot(ui, if live { theme::LIVE } else { theme::SUCCESS }, 6.0);
                    ui.label(theme::muted(if live {
                        "Encoder H.264 · Go Live"
                    } else if self.screen == Screen::Host {
                        if self.capture_active() {
                            "Capture layar · live"
                        } else {
                            "Preview · test pattern"
                        }
                    } else {
                        "Siap · tanpa koneksi"
                    }));
                    ui.add_space(10.0);
                    widgets::separator_vertical(ui);
                    ui.add_space(10.0);
                    widgets::stat_pill(ui, "UI", &format!("{:.0} fps", self.ui_fps()), false);
                    let rtt = self
                        .host_rtt_ms
                        .map(|rtt| format!("{rtt} ms"))
                        .unwrap_or_else(|| "—".to_owned());
                    let bitrate = self
                        .host_peer_stats
                        .map(|(kbps, _)| {
                            if kbps >= 1_000 {
                                format!("{:.1} Mbps", kbps as f32 / 1000.0)
                            } else {
                                format!("{kbps} kbps")
                            }
                        })
                        .unwrap_or_else(|| "—".to_owned());
                    widgets::stat_pill(ui, "RTT", &rtt, false);
                    widgets::stat_pill(ui, "Bitrate", &bitrate, false);
                    let av = self
                        .host_av_skew_us
                        .map(|us| format!("{:+.0} ms", us as f64 / 1000.0))
                        .unwrap_or_else(|| "—".to_owned());
                    widgets::stat_pill(ui, "AV", &av, false);
                    let dropped = self.live_status.frames_dropped + self.live_dropped_audio_frames;
                    widgets::stat_pill(ui, "Drop", &dropped.to_string(), dropped > 0);
                    widgets::stat_pill(ui, "CPU", "—", false);
                    widgets::stat_pill(ui, "GPU", "—", false);

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(theme::muted(format!(
                            "v{} · proto {}",
                            env!("CARGO_PKG_VERSION"),
                            duocast_protocol::PROTOCOL_VERSION
                        )));
                        ui.add_space(8.0);
                        ui.label(theme::muted(format!(
                            "Kanvas {}×{}",
                            self.scene.canvas.width, self.scene.canvas.height
                        )));
                    });
                });
            });
    }

    fn draw_dialogs(&mut self, ctx: &egui::Context) {
        dialogs::settings_window(self, ctx);
        dialogs::diagnostics_window(self, ctx);
        dialogs::destination_window(self, ctx);
        dialogs::preview_window(self, ctx);
    }

    #[allow(deprecated)]
    fn draw_toast(&mut self, ctx: &egui::Context) {
        let Some(toast) = &self.toast else {
            return;
        };
        let elapsed = toast.created.elapsed();
        if elapsed > Duration::from_secs(5) {
            self.toast = None;
            return;
        }
        let (color, icon) = match toast.kind {
            ToastKind::Info => (theme::ACCENT, "i"),
            ToastKind::Success => (theme::SUCCESS, "✓"),
            ToastKind::Warning => (theme::WARNING, "!"),
            ToastKind::Error => (theme::DANGER, "×"),
        };
        egui::Area::new(egui::Id::new("toast"))
            .anchor(egui::Align2::CENTER_BOTTOM, [0.0, -46.0])
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                egui::Frame::NONE
                    .fill(theme::PANEL_2)
                    .stroke(egui::Stroke::new(1.0, color))
                    .corner_radius(egui::CornerRadius::same(theme::RADIUS_MD))
                    .inner_margin(egui::Margin::symmetric(14, 10))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(icon)
                                    .font(egui::FontId::new(
                                        13.0,
                                        egui::FontFamily::Name(theme::FAMILY_BOLD.into()),
                                    ))
                                    .color(color),
                            );
                            ui.label(theme::body(&toast.message));
                        });
                    });
            });
        ctx.request_repaint_after(Duration::from_millis(100));
    }

    fn persist_if_dirty(&mut self) {
        if self.config_dirty {
            match self.config.save(&self.paths.config_file()) {
                Ok(()) => {
                    self.config_dirty = false;
                    tracing::info!("configuration saved");
                }
                Err(err) => {
                    self.config_dirty = false;
                    self.toast(
                        format!("Pengaturan gagal disimpan: {err}"),
                        ToastKind::Error,
                    );
                }
            }
        }
        if self.scene_dirty {
            self.scene_dirty = false;
            if let Some(db) = &mut self.db {
                match db.save_scene("default", &self.scene) {
                    Ok(()) => {
                        self.refresh_scene_summaries();
                    }
                    Err(err) => {
                        self.toast(format!("Scene gagal disimpan: {err}"), ToastKind::Error)
                    }
                }
            }
        }
    }
}

impl Drop for DuoCastApp {
    fn drop(&mut self) {
        // Finalize an active recording and persist the session summary when the
        // window closes while Go Live is running.
        self.stop_live();
    }
}

impl eframe::App for DuoCastApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if ctx.input(|input| input.viewport().close_requested())
            && self.live.is_some()
            && self.screenshot.is_none()
        {
            // Hiding or minimizing the window throttles the UI render loop,
            // which would stall the program frames. Keep the window visible and
            // require Stop before closing; a tray/background pipeline is future
            // work.
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.toast(
                "Go Live masih berjalan. Tekan Stop dulu sebelum menutup jendela.",
                ToastKind::Warning,
            );
        }
        self.tick(&ctx);
        self.poll_audio_devices();
        self.poll_monitors();
        self.sync_capture(&ctx);
        self.sync_links();
        self.poll_live_status();
        self.poll_destination_tests();
        self.poll_disk_warning();
        self.update_compositor();
        self.handle_shortcuts(&ctx);
        self.top_bar(ui);
        self.status_bar(ui);

        if self.config.general.ui_scale != self.ui_scale_applied {
            self.ui_scale_applied = self.config.general.ui_scale;
            ctx.set_zoom_factor(self.ui_scale_applied);
        }

        match self.screen {
            Screen::RoleSelect => {
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE.fill(theme::BG))
                    .show(ui, |ui| screens::role_select(self, ui));
            }
            Screen::Host => {
                egui::Panel::left("left_panel")
                    .exact_size(240.0)
                    .resizable(false)
                    .frame(
                        egui::Frame::NONE
                            .fill(theme::PANEL)
                            .stroke(egui::Stroke::new(1.0, theme::LINE))
                            .inner_margin(egui::Margin::symmetric(12, 12)),
                    )
                    .show(ui, |ui| screens::host_left(self, ui));

                egui::Panel::right("right_panel")
                    .exact_size(268.0)
                    .resizable(false)
                    .frame(
                        egui::Frame::NONE
                            .fill(theme::PANEL)
                            .stroke(egui::Stroke::new(1.0, theme::LINE))
                            .inner_margin(egui::Margin::symmetric(12, 12)),
                    )
                    .show(ui, |ui| screens::host_right(self, ui));

                egui::CentralPanel::default()
                    .frame(
                        egui::Frame::NONE
                            .fill(theme::BG)
                            .inner_margin(egui::Margin::same(12)),
                    )
                    .show(ui, |ui| screens::host_center(self, ui));
            }
            Screen::Agent => {
                egui::CentralPanel::default()
                    .frame(
                        egui::Frame::NONE
                            .fill(theme::BG)
                            .inner_margin(egui::Margin::same(20)),
                    )
                    .show(ui, |ui| screens::agent(self, ui));
            }
        }

        self.draw_dialogs(&ctx);
        self.draw_toast(&ctx);
        self.persist_if_dirty();

        self.frames_rendered += 1;
        if let Some(path) = self.screenshot.clone()
            && self.frames_rendered >= self.screenshot_frames
            && !self.screenshot_requested
        {
            self.screenshot_requested = true;
            let ctx_for_close = ctx.clone();
            ctx.request_screenshot(move |image| {
                let pixels = image.pixels();
                let mut rgba = Vec::with_capacity(pixels.len() * 4);
                for pixel in pixels {
                    rgba.extend_from_slice(&pixel.to_array());
                }
                if let Some(buffer) =
                    image::RgbaImage::from_raw(image.width() as u32, image.height() as u32, rgba)
                {
                    if let Err(err) = buffer.save(&path) {
                        eprintln!("screenshot gagal: {err}");
                    } else {
                        eprintln!("screenshot: {}", path.display());
                    }
                }
                ctx_for_close.send_viewport_cmd(egui::ViewportCommand::Close);
            });
        }

        if self.screenshot.is_some() && !self.screenshot_requested {
            ctx.request_repaint();
        }
        if self.screen != Screen::RoleSelect {
            ctx.request_repaint_after(Duration::from_millis(16));
        }
    }
}

pub fn default_agent_code() -> String {
    format_pair_code(&new_pair_code())
}

/// Free bytes on the volume that contains `path`.
#[cfg(windows)]
fn free_disk_bytes(path: &std::path::Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;

    unsafe extern "system" {
        fn GetDiskFreeSpaceExW(
            directory: *const u16,
            free_bytes_available: *mut u64,
            total_bytes: *mut u64,
            total_free_bytes: *mut u64,
        ) -> i32;
    }

    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut free = 0u64;
    // SAFETY: `wide` is NUL-terminated and the output pointer is valid.
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut free,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    (ok != 0).then_some(free)
}

#[cfg(not(windows))]
fn free_disk_bytes(_path: &std::path::Path) -> Option<u64> {
    None
}

fn resolve_monitor(monitors: &[MonitorInfo], selected_name: Option<&str>) -> Option<usize> {
    if monitors.is_empty() {
        return None;
    }
    if let Some(name) = selected_name
        && let Some(index) = monitors.iter().position(|monitor| monitor.name == name)
    {
        return Some(index);
    }
    Some(
        monitors
            .iter()
            .position(|monitor| monitor.primary)
            .unwrap_or(0),
    )
}

fn format_frame_size(bytes: usize) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else {
        format!("{:.0} KB", bytes as f32 / 1024.0)
    }
}

fn parse_host_addr(input: &str) -> Option<SocketAddr> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(addr) = trimmed.parse::<SocketAddr>() {
        return Some(addr);
    }
    let port = duocast_session::DEFAULT_BIND
        .rsplit(':')
        .next()
        .and_then(|port| port.parse::<u16>().ok())
        .unwrap_or(47_800);
    format!("{trimmed}:{port}").parse().ok()
}

#[cfg(test)]
mod tests {
    use super::resolve_monitor;
    use duocast_capture::MonitorInfo;

    fn monitor(index: usize, name: &str, primary: bool) -> MonitorInfo {
        MonitorInfo {
            index,
            name: name.into(),
            width: 1920,
            height: 1080,
            primary,
        }
    }

    #[test]
    fn monitor_resolution_keeps_the_selected_display() {
        let monitors = vec![monitor(0, "A", false), monitor(1, "B", true)];
        assert_eq!(resolve_monitor(&monitors, Some("A")), Some(0));
        assert_eq!(resolve_monitor(&monitors, Some("B")), Some(1));
    }

    #[test]
    fn monitor_resolution_falls_back_to_primary() {
        let monitors = vec![monitor(0, "A", false), monitor(1, "B", true)];
        assert_eq!(resolve_monitor(&monitors, Some("gone")), Some(1));
        assert_eq!(resolve_monitor(&monitors, None), Some(1));
        assert_eq!(resolve_monitor(&[], Some("A")), None);
    }
}
