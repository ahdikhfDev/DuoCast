//! Egui application shell.
//!
//! Phase 1 deliberately stops at a live, editable preview. Capture, QUIC transport
//! and RTMP encoding appear in later phases; the UI labels that boundary instead of
//! pretending a stream is running.

use std::time::{Duration, Instant};

use duocast_core::config::Config;
use duocast_core::error::UiError;
use duocast_core::ids::{format_pair_code, new_pair_code, normalize_pair_code};
use duocast_core::paths::AppPaths;
use duocast_core::scene::Scene;
use duocast_core::state::{AppMode, AppPhase};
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
    pub open_settings: bool,
    pub open_diagnostics: bool,
}

impl Default for Bootstrap {
    fn default() -> Self {
        Self {
            mode: AppMode::Host,
            screen: None,
            agent_code: None,
            screenshot: None,
            open_settings: false,
            open_diagnostics: false,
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

#[derive(Debug, Clone)]
pub struct Toast {
    pub message: String,
    pub kind: ToastKind,
    pub created: Instant,
}

pub struct AgentState {
    pub code: String,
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
    pub mode: AppMode,
    pub screen: Screen,
    pub phase: AppPhase,
    pub(crate) canvas: CanvasState,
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
            mode: bootstrap.mode,
            screen: bootstrap.screen.unwrap_or(if config_warning.is_some() {
                Screen::Host
            } else {
                Screen::RoleSelect
            }),
            phase: AppPhase::Ready,
            canvas: CanvasState::default(),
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
        app.ui_scale_applied = app.config.general.ui_scale;
        cc.egui_ctx.set_zoom_factor(app.ui_scale_applied);
        if bootstrap.open_settings {
            app.open_settings();
        }
        if bootstrap.open_diagnostics {
            app.open_diagnostics();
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

    pub fn open_settings(&mut self) {
        self.config_edit = Some(self.config.clone());
        self.show_settings = true;
    }

    pub fn open_diagnostics(&mut self) {
        self.diagnostics = DiagnosticsState::collect(&self.paths, self.db.as_ref(), &self.config);
        self.show_diagnostics = true;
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

    fn ui_fps(&self) -> f32 {
        (1.0 / self.smoothed_dt).clamp(0.0, 240.0)
    }

    fn go_live(&mut self) {
        if self.enabled_output_count() == 0 {
            self.toast(
                "Tambahkan minimal satu tujuan RTMP yang aktif.",
                ToastKind::Warning,
            );
            return;
        }
        self.toast(
            "Encoder dan fan-out RTMP aktif di Fase 6. Preview dan layout sudah bisa dipakai sekarang.",
            ToastKind::Info,
        );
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
                    theme::chip(ui, "FASE 1 · PREVIEW", theme::ACCENT, theme::ACCENT_SOFT);
                    ui.add_space(18.0);

                    if widgets::mode_switch(ui, &mut self.mode) {
                        self.screen = match self.mode {
                            AppMode::Host => Screen::Host,
                            AppMode::Agent => Screen::Agent,
                        };
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let live = ui
                            .add(theme::live_button("Go Live"))
                            .on_hover_text("Encoder dan RTMP diaktifkan di Fase 6");
                        if live.clicked() {
                            self.go_live();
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
                    theme::status_dot(ui, theme::SUCCESS, 6.0);
                    ui.label(theme::muted(if self.screen == Screen::Host {
                        "Preview · test pattern"
                    } else {
                        "Siap · tanpa koneksi"
                    }));
                    ui.add_space(10.0);
                    widgets::separator_vertical(ui);
                    ui.add_space(10.0);
                    widgets::stat_pill(ui, "UI", &format!("{:.0} fps", self.ui_fps()), false);
                    widgets::stat_pill(ui, "RTT", "—", false);
                    widgets::stat_pill(ui, "Bitrate", "—", false);
                    widgets::stat_pill(ui, "Drop", "0", false);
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

impl eframe::App for DuoCastApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.tick(&ctx);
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
            && self.frames_rendered >= 8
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
