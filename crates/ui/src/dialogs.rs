//! Settings, diagnostics, destination editor and preview dialogs.

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use egui::{Align, CornerRadius, FontFamily, FontId, Layout, Stroke};

use duocast_core::config::{Config, RecordingFormat};
use duocast_core::ids::new_room_id;
use duocast_storage::{Database, Destination, SecretStore};

use crate::app::{DuoCastApp, ToastKind};
use crate::preview;
use crate::theme;
use crate::widgets;

#[derive(Default)]
pub struct DiagnosticsState {
    pub report: String,
    pub log_tail: String,
    pub copied_at: Option<Instant>,
}

impl DiagnosticsState {
    pub fn collect(
        paths: &duocast_core::paths::AppPaths,
        db: Option<&Database>,
        config: &Config,
    ) -> Self {
        let mut report = String::new();
        report.push_str("DuoCast diagnostics\n");
        report.push_str(&format!("version: {}\n", env!("CARGO_PKG_VERSION")));
        report.push_str(&format!(
            "protocol: {}\n",
            duocast_protocol::PROTOCOL_VERSION
        ));
        report.push_str(&format!("os: {}\n", std::env::consts::OS));
        report.push_str(&format!("arch: {}\n", std::env::consts::ARCH));
        report.push_str("renderer: wgpu (eframe)\n");
        #[cfg(windows)]
        {
            report.push_str("capture_backend: Windows Graphics Capture (WGC) / D3D11\n");
            report.push_str("audio_backend: WASAPI shared mode + loopback\n");
        }
        #[cfg(not(windows))]
        {
            report.push_str("capture_backend: unsupported on this platform (Phase 8)\n");
            report.push_str("audio_backend: unsupported on this platform (Phase 8)\n");
        }
        report.push_str(&format!("config: {}\n", paths.config_file().display()));
        report.push_str(&format!("database: {}\n", paths.database_file().display()));
        report.push_str(&format!("logs: {}\n", paths.logs_dir().display()));
        report.push_str(&format!("relay: {}\n", config.network.relay_url));
        report.push_str(&format!("ui_scale: {:.2}\n", config.general.ui_scale));
        report.push_str(&format!(
            "canvas: {}x{} @ {} fps\n",
            config.canvas.width, config.canvas.height, config.canvas.fps
        ));
        report.push_str(&format!("bitrate: {} kbps\n", config.canvas.bitrate_kbps));
        report.push_str(&format!("encoder: {}\n", config.encoder.preference));
        report.push_str("stream_keys: <keychain, not reported>\n");

        if let Some(db) = db {
            report.push_str(&format!("db_schema: {:?}\n", db.schema_version().ok()));
            report.push_str(&format!("db_integrity: {:?}\n", db.check_integrity().ok()));
            report.push_str(&format!(
                "scenes: {:?}\n",
                db.list_scenes("default").map(|s| s.len()).ok()
            ));
            report.push_str(&format!(
                "destinations: {:?}\n",
                db.list_destinations("default").map(|d| d.len()).ok()
            ));
        } else {
            report.push_str("database: unavailable\n");
        }

        let log_tail = read_log_tail(&paths.logs_dir(), 60);
        Self {
            report,
            log_tail,
            copied_at: None,
        }
    }
}

fn read_log_tail(dir: &Path, max_lines: usize) -> String {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return "(belum ada file log)".to_owned();
    };
    let mut newest: Option<(SystemTime, std::path::PathBuf)> = None;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Ok(meta) = entry.metadata() else { continue };
        let modified = meta.modified().unwrap_or(UNIX_EPOCH);
        if newest.as_ref().is_none_or(|(time, _)| modified > *time) {
            newest = Some((modified, path));
        }
    }
    let Some((_, path)) = newest else {
        return "(belum ada file log)".to_owned();
    };
    let Ok(mut file) = std::fs::File::open(&path) else {
        return "(log tidak bisa dibuka)".to_owned();
    };
    let len = file.metadata().map(|m| m.len()).unwrap_or(0);
    let start = len.saturating_sub(48 * 1024);
    if file.seek(SeekFrom::Start(start)).is_err() {
        return "(log tidak bisa dibaca)".to_owned();
    }
    let mut buf = String::new();
    let _ = file.read_to_string(&mut buf);
    let lines: Vec<&str> = buf.lines().rev().take(max_lines).collect();
    lines.into_iter().rev().collect::<Vec<_>>().join("\n")
}

pub fn settings_window(app: &mut DuoCastApp, ctx: &egui::Context) {
    if !app.show_settings {
        return;
    }
    let mut open = app.show_settings;
    let mut edit = app
        .config_edit
        .clone()
        .unwrap_or_else(|| app.config.clone());
    let mut save = false;
    let mut cancel = false;
    let mut reset = false;
    let active_outputs = app.destinations.iter().filter(|d| d.enabled).count();

    egui::Window::new("Pengaturan")
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_width(520.0)
        .frame(
            egui::Frame::NONE
                .fill(theme::PANEL)
                .stroke(Stroke::new(1.0, theme::LINE))
                .corner_radius(CornerRadius::same(theme::RADIUS_LG))
                .inner_margin(egui::Margin::same(16)),
        )
        .show(ctx, |ui| {
            ui.label(theme::muted("Perubahan disimpan ke config.toml. Stream key tidak pernah masuk file ini."));
            ui.add_space(6.0);
            egui::ScrollArea::vertical()
                .max_height(500.0)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.label(theme::heading("Umum"));
                    egui::Grid::new("general_settings")
                        .num_columns(2)
                        .spacing([16.0, 8.0])
                        .show(ui, |ui| {
                            ui.label(theme::body("Skala UI"));
                            ui.add(
                                egui::Slider::new(&mut edit.general.ui_scale, 0.9..=1.3)
                                    .step_by(0.05)
                                    .suffix("×"),
                            );
                            ui.end_row();
                            ui.label(theme::body("Bahasa"));
                            ui.label(theme::mono("Indonesia"));
                            ui.end_row();
                            ui.label(theme::body("Gerak dikurangi"));
                            ui.checkbox(&mut edit.general.reduced_motion, "");
                            ui.end_row();
                            ui.label(theme::body("Snapshot pemulihan"));
                            ui.checkbox(&mut edit.general.save_recovery_snapshot, "");
                            ui.end_row();
                        });

                    ui.add_space(10.0);
                    ui.label(theme::heading("Stream"));
                    egui::Grid::new("stream_settings")
                        .num_columns(2)
                        .spacing([16.0, 8.0])
                        .show(ui, |ui| {
                            ui.label(theme::body("Resolusi kanvas"));
                            egui::ComboBox::from_id_salt("canvas_res")
                                .selected_text(format!("{}×{}", edit.canvas.width, edit.canvas.height))
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(&mut edit.canvas.width, 1920, "1920×1080");
                                    ui.selectable_value(&mut edit.canvas.width, 1280, "1280×720");
                                    edit.canvas.height = if edit.canvas.width == 1920 { 1080 } else { 720 };
                                });
                            ui.end_row();
                            ui.label(theme::body("FPS"));
                            egui::ComboBox::from_id_salt("canvas_fps")
                                .selected_text(format!("{} fps", edit.canvas.fps))
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(&mut edit.canvas.fps, 30, "30 fps");
                                    ui.selectable_value(&mut edit.canvas.fps, 60, "60 fps");
                                });
                            ui.end_row();
                            ui.label(theme::body("Bitrate"));
                            ui.add(
                                egui::Slider::new(&mut edit.canvas.bitrate_kbps, 1_500..=12_000)
                                    .suffix(" kbps")
                                    .step_by(100.0),
                            );
                            ui.end_row();
                            ui.label(theme::body("Keyframe"));
                            ui.add(egui::Slider::new(&mut edit.canvas.keyframe_seconds, 1..=4).suffix(" s"));
                            ui.end_row();
                            ui.label(theme::body("Encoder"));
                            egui::ComboBox::from_id_salt("encoder")
                                .selected_text(edit.encoder.preference.to_uppercase())
                                .show_ui(ui, |ui| {
                                    for encoder in ["auto", "nvenc", "amf", "qsv", "videotoolbox", "openh264"] {
                                        ui.selectable_value(&mut edit.encoder.preference, encoder.to_owned(), encoder.to_uppercase());
                                    }
                                });
                            ui.end_row();
                            ui.label(theme::body("Total upload"));
                            ui.label(theme::mono(format!(
                                "{} × {} tujuan = {}",
                                duocast_core::stats::format_kbps(edit.canvas.bitrate_kbps),
                                active_outputs,
                                duocast_core::stats::format_kbps(edit.canvas.bitrate_kbps * active_outputs as u32)
                            )));
                            ui.end_row();
                        });
                    ui.label(theme::muted("H.264 High · CBR · tanpa B-frame · zerolatency (Fase 6)."));

                    ui.add_space(10.0);
                    ui.label(theme::heading("Jaringan"));
                    egui::Grid::new("network_settings")
                        .num_columns(2)
                        .spacing([16.0, 8.0])
                        .show(ui, |ui| {
                            ui.label(theme::body("Relay URL"));
                            ui.add(egui::TextEdit::singleline(&mut edit.network.relay_url).desired_width(300.0));
                            ui.end_row();
                            ui.label(theme::body("Port LAN"));
                            ui.add(egui::DragValue::new(&mut edit.network.lan_port).range(1024..=65535));
                            ui.end_row();
                            ui.label(theme::body("Utamakan LAN"));
                            ui.checkbox(&mut edit.network.prefer_lan, "");
                            ui.end_row();
                        });

                    ui.add_space(10.0);
                    ui.label(theme::heading("Rekaman"));
                    egui::Grid::new("recording_settings")
                        .num_columns(2)
                        .spacing([16.0, 8.0])
                        .show(ui, |ui| {
                            ui.label(theme::body("Format"));
                            egui::ComboBox::from_id_salt("recording_format")
                                .selected_text(match edit.recording.format {
                                    RecordingFormat::Mkv => "MKV",
                                    RecordingFormat::Mp4 => "MP4 fragmented",
                                })
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(&mut edit.recording.format, RecordingFormat::Mkv, "MKV");
                                    ui.selectable_value(&mut edit.recording.format, RecordingFormat::Mp4, "MP4 fragmented");
                                });
                            ui.end_row();
                            ui.label(theme::body("Folder"));
                            ui.label(theme::mono(
                                edit.recording
                                    .directory
                                    .as_deref()
                                    .map(|p| p.display().to_string())
                                    .unwrap_or_else(|| app.paths.recordings_dir.display().to_string()),
                            ));
                            ui.end_row();
                        });

                    ui.add_space(10.0);
                    ui.label(theme::heading("Tentang"));
                    ui.label(theme::muted(format!(
                        "DuoCast {} · protokol v{} · Rust 2024 · egui/wgpu",
                        env!("CARGO_PKG_VERSION"),
                        duocast_protocol::PROTOCOL_VERSION
                    )));
                    ui.label(theme::muted(
                        "Lisensi produk masih keputusan terbuka; FFmpeg LGPL + hardware/OpenH264 adalah jalur default.",
                    ));
                });

            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui.add(theme::accent_button("Simpan")).clicked() {
                    save = true;
                }
                if ui.add(theme::ghost_button("Batal")).clicked() {
                    cancel = true;
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add(egui::Button::new(theme::small("Reset ke default")).fill(theme::PANEL).stroke(Stroke::NONE))
                        .clicked()
                    {
                        reset = true;
                    }
                });
            });
        });

    if reset {
        edit = Config::default();
    }
    if save {
        match edit.save(&app.paths.config_file()) {
            Ok(()) => {
                app.config = edit;
                app.config_dirty = false;
                app.ui_scale_applied = app.config.general.ui_scale;
                ctx.set_zoom_factor(app.ui_scale_applied);
                app.show_settings = false;
                app.config_edit = None;
                app.toast("Pengaturan disimpan.", ToastKind::Success);
            }
            Err(err) => {
                app.config_edit = Some(edit);
                app.toast(
                    format!("Pengaturan gagal disimpan: {err}"),
                    ToastKind::Error,
                );
            }
        }
    } else if cancel || !open {
        app.show_settings = false;
        app.config_edit = None;
    } else {
        app.config_edit = Some(edit);
    }
}

pub fn diagnostics_window(app: &mut DuoCastApp, ctx: &egui::Context) {
    if !app.show_diagnostics {
        return;
    }
    let mut open = app.show_diagnostics;
    let mut refresh = false;
    let mut copy = false;
    let sessions = app
        .db
        .as_ref()
        .and_then(|db| db.recent_sessions(8).ok())
        .unwrap_or_default();
    let events = sessions
        .first()
        .and_then(|session| {
            app.db
                .as_ref()
                .and_then(|db| db.recent_events(session.id, 5).ok())
        })
        .unwrap_or_default();
    egui::Window::new("Diagnostik")
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_width(640.0)
        .default_height(560.0)
        .vscroll(true)
        .frame(
            egui::Frame::NONE
                .fill(theme::PANEL)
                .stroke(Stroke::new(1.0, theme::LINE))
                .corner_radius(CornerRadius::same(theme::RADIUS_LG))
                .inner_margin(egui::Margin::same(16)),
        )
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(theme::heading("Laporan sistem"));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add(theme::ghost_button("Segarkan")).clicked() {
                        refresh = true;
                    }
                    if ui.add(theme::accent_button("Salin laporan")).clicked() {
                        copy = true;
                    }
                });
            });
            ui.label(theme::muted(
                "Laporan tidak memuat stream key, frame, audio, atau isi layar.",
            ));
            ui.add_space(6.0);
            ui.add(
                egui::TextEdit::multiline(&mut app.diagnostics.report.clone())
                    .font(egui::TextStyle::Monospace)
                    .desired_width(f32::INFINITY)
                    .desired_rows(8)
                    .interactive(false),
            );
            ui.add_space(8.0);
            ui.label(theme::heading("Log terbaru"));
            ui.add(
                egui::TextEdit::multiline(&mut app.diagnostics.log_tail.clone())
                    .font(egui::TextStyle::Monospace)
                    .desired_width(f32::INFINITY)
                    .desired_rows(6)
                    .interactive(false),
            );
            ui.add_space(8.0);
            ui.label(theme::heading("Riwayat sesi"));
            if sessions.is_empty() {
                ui.label(theme::muted(
                    "Belum ada sesi. Riwayat muncul setelah Go Live dijalankan.",
                ));
            } else {
                egui::Grid::new("session_history")
                    .num_columns(6)
                    .striped(true)
                    .show(ui, |ui| {
                        for header in ["Mulai (UTC)", "Durasi", "FPS", "Bitrate", "Drop", "Error"] {
                            ui.label(theme::muted(header));
                        }
                        ui.end_row();
                        for session in &sessions {
                            ui.label(theme::small(format_unix_ts(session.started_at)));
                            ui.label(theme::small(format!("{} s", session.duration_s)));
                            ui.label(theme::small(format!("{:.1}", session.avg_fps)));
                            ui.label(theme::small(format!("{} kbps", session.avg_bitrate)));
                            ui.label(theme::small(session.dropped_frames.to_string()));
                            ui.label(theme::small(session.output_errors.to_string()));
                            ui.end_row();
                        }
                    });
                if !events.is_empty() {
                    ui.add_space(4.0);
                    ui.label(theme::muted("Event sesi terakhir:"));
                    for event in &events {
                        ui.label(theme::small(format!(
                            "{}  {}  {}",
                            format_unix_ts(event.ts),
                            event.code,
                            event.message
                        )));
                    }
                }
            }
        });

    if refresh {
        app.open_diagnostics();
    }
    if copy {
        let text = format!(
            "{}\n\n--- log tail ---\n{}\n",
            app.diagnostics.report, app.diagnostics.log_tail
        );
        ctx.copy_text(text);
        app.diagnostics.copied_at = Some(Instant::now());
        app.toast("Laporan diagnostik disalin.", ToastKind::Success);
    }
    if !open {
        app.show_diagnostics = false;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    YouTube,
    Twitch,
    Custom,
}

impl Platform {
    fn label(self) -> &'static str {
        match self {
            Self::YouTube => "YouTube",
            Self::Twitch => "Twitch",
            Self::Custom => "Custom RTMP",
        }
    }

    fn default_url(self) -> &'static str {
        match self {
            Self::YouTube => "rtmp://a.rtmp.youtube.com/live2",
            Self::Twitch => "rtmp://live.twitch.tv/app",
            Self::Custom => "rtmp://",
        }
    }

    fn from_str(value: &str) -> Self {
        match value {
            "youtube" => Self::YouTube,
            "twitch" => Self::Twitch,
            _ => Self::Custom,
        }
    }

    fn slug(self) -> &'static str {
        match self {
            Self::YouTube => "youtube",
            Self::Twitch => "twitch",
            Self::Custom => "custom",
        }
    }
}

pub struct DestinationForm {
    pub id: Option<String>,
    pub name: String,
    pub platform: Platform,
    pub rtmp_url: String,
    pub stream_key: String,
    pub enabled: bool,
    pub has_existing_key: bool,
    pub error: Option<String>,
    pub confirm_delete: bool,
}

impl DestinationForm {
    pub fn new(existing: usize) -> Self {
        let (platform, name) = match existing {
            0 => (Platform::YouTube, "YouTube"),
            1 => (Platform::Twitch, "Twitch"),
            _ => (Platform::Custom, "RTMP kustom"),
        };
        Self {
            id: None,
            name: name.to_owned(),
            platform,
            rtmp_url: platform.default_url().to_owned(),
            stream_key: String::new(),
            enabled: true,
            has_existing_key: false,
            error: None,
            confirm_delete: false,
        }
    }

    pub fn edit(destination: &Destination, secrets: &SecretStore) -> Self {
        let has_existing_key = secrets
            .get_stream_key("default", &destination.id)
            .ok()
            .flatten()
            .is_some();
        Self {
            id: Some(destination.id.clone()),
            name: destination.name.clone(),
            platform: Platform::from_str(&destination.platform),
            rtmp_url: destination.rtmp_url.clone(),
            stream_key: String::new(),
            enabled: destination.enabled,
            has_existing_key,
            error: None,
            confirm_delete: false,
        }
    }
}

pub fn destination_window(app: &mut DuoCastApp, ctx: &egui::Context) {
    if !app.show_destination_editor {
        return;
    }
    let Some(mut form) = app.destination_form.take() else {
        app.show_destination_editor = false;
        return;
    };
    let mut open = app.show_destination_editor;
    let mut save = false;
    let mut cancel = false;
    let mut delete = false;
    let editing = form.id.is_some();

    egui::Window::new(if editing {
        "Edit tujuan RTMP"
    } else {
        "Tambah tujuan RTMP"
    })
    .open(&mut open)
    .collapsible(false)
    .resizable(false)
    .default_width(440.0)
    .frame(
        egui::Frame::NONE
            .fill(theme::PANEL)
            .stroke(Stroke::new(1.0, theme::LINE))
            .corner_radius(CornerRadius::same(theme::RADIUS_LG))
            .inner_margin(egui::Margin::same(16)),
    )
    .show(ctx, |ui| {
        ui.label(theme::muted(
            "Stream key disimpan di OS keychain, bukan di config atau SQLite.",
        ));
        ui.add_space(6.0);
        ui.label(theme::body("Nama"));
        ui.add(
            egui::TextEdit::singleline(&mut form.name)
                .desired_width(f32::INFINITY)
                .hint_text("YouTube utama"),
        );
        ui.add_space(4.0);
        ui.label(theme::body("Platform"));
        egui::ComboBox::from_id_salt("destination_platform")
            .selected_text(form.platform.label())
            .width(ui.available_width())
            .show_ui(ui, |ui| {
                for platform in [Platform::YouTube, Platform::Twitch, Platform::Custom] {
                    if ui
                        .selectable_label(form.platform == platform, platform.label())
                        .clicked()
                    {
                        if form.rtmp_url == form.platform.default_url()
                            || form.rtmp_url.trim().is_empty()
                        {
                            form.rtmp_url = platform.default_url().to_owned();
                        }
                        form.platform = platform;
                    }
                }
            });
        ui.add_space(4.0);
        ui.label(theme::body("RTMP URL"));
        ui.add(
            egui::TextEdit::singleline(&mut form.rtmp_url)
                .desired_width(f32::INFINITY)
                .hint_text("rtmp://host/app"),
        );
        ui.add_space(4.0);
        ui.label(theme::body("Stream key"));
        let hint = if form.has_existing_key {
            "Tersimpan di keychain — isi untuk mengganti"
        } else {
            "Tempel stream key di sini"
        };
        ui.add(
            egui::TextEdit::singleline(&mut form.stream_key)
                .password(true)
                .desired_width(f32::INFINITY)
                .hint_text(hint),
        );
        if form.has_existing_key {
            ui.label(theme::muted("Kosongkan untuk mempertahankan key yang ada."));
        }
        ui.add_space(4.0);
        ui.checkbox(&mut form.enabled, theme::body("Aktifkan tujuan ini"));
        if let Some(error) = &form.error {
            ui.add_space(6.0);
            ui.label(
                egui::RichText::new(error)
                    .font(FontId::new(11.5, FontFamily::Proportional))
                    .color(theme::DANGER),
            );
        }

        ui.add_space(12.0);
        ui.horizontal(|ui| {
            if ui.add(theme::accent_button("Simpan")).clicked() {
                save = true;
            }
            if ui.add(theme::ghost_button("Batal")).clicked() {
                cancel = true;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if editing {
                    let label = if form.confirm_delete {
                        "Hapus?"
                    } else {
                        "Hapus"
                    };
                    if ui
                        .add(
                            egui::Button::new(theme::small(label))
                                .fill(theme::PANEL)
                                .stroke(Stroke::new(1.0, theme::DANGER)),
                        )
                        .clicked()
                    {
                        if form.confirm_delete {
                            delete = true;
                        } else {
                            form.confirm_delete = true;
                        }
                    }
                }
            });
        });
    });

    if save {
        match validate_destination(&form) {
            Ok(()) => {
                let id = form
                    .id
                    .clone()
                    .unwrap_or_else(|| new_room_id().to_ascii_lowercase());
                let key_required = !form.has_existing_key && form.stream_key.trim().is_empty();
                if key_required {
                    form.error = Some("Stream key wajib diisi untuk tujuan baru.".to_owned());
                } else {
                    if !form.stream_key.trim().is_empty()
                        && let Err(err) =
                            app.secrets
                                .set_stream_key("default", &id, form.stream_key.trim())
                    {
                        form.error = Some(format!("Keychain gagal menyimpan key: {err}"));
                    }
                    if form.error.is_none() {
                        let destination = Destination {
                            id: id.clone(),
                            profile_id: "default".to_owned(),
                            name: form.name.trim().to_owned(),
                            platform: form.platform.slug().to_owned(),
                            rtmp_url: normalize_rtmp_url(form.rtmp_url.trim()),
                            enabled: form.enabled,
                            created_at: now(),
                        };
                        let result = app
                            .db
                            .as_mut()
                            .ok_or_else(|| "database tidak tersedia".to_owned())
                            .and_then(|db| {
                                db.upsert_destination(&destination)
                                    .map_err(|e| e.to_string())
                            });
                        match result {
                            Ok(()) => {
                                app.reload_destinations();
                                app.show_destination_editor = false;
                                app.destination_form = None;
                                app.toast("Tujuan RTMP disimpan.", ToastKind::Success);
                                return;
                            }
                            Err(err) => form.error = Some(format!("Tujuan gagal disimpan: {err}")),
                        }
                    }
                }
            }
            Err(err) => form.error = Some(err),
        }
    }

    if delete && let Some(id) = &form.id {
        if let Some(db) = &mut app.db {
            let _ = db.delete_destination(id);
        }
        let _ = app.secrets.delete_stream_key("default", id);
        app.reload_destinations();
        app.show_destination_editor = false;
        app.destination_form = None;
        app.toast("Tujuan dihapus.", ToastKind::Info);
        return;
    }

    if cancel || !open {
        app.show_destination_editor = false;
        app.destination_form = None;
    } else {
        app.destination_form = Some(form);
    }
}

fn validate_destination(form: &DestinationForm) -> Result<(), String> {
    if form.name.trim().is_empty() {
        return Err("Nama tujuan wajib diisi.".to_owned());
    }
    let url = form.rtmp_url.trim();
    if !(url.starts_with("rtmp://") || url.starts_with("rtmps://")) {
        return Err("URL harus dimulai dengan rtmp:// atau rtmps://.".to_owned());
    }
    if url.ends_with('/') {
        return Err("URL belum lengkap: tambahkan path aplikasi (mis. /live2).".to_owned());
    }
    Ok(())
}

fn normalize_rtmp_url(url: &str) -> String {
    url.trim_end_matches('/').to_owned()
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Unix seconds to a compact UTC timestamp for the session history table.
fn format_unix_ts(ts: i64) -> String {
    let days = ts.div_euclid(86_400);
    let seconds = ts.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}",
        seconds / 3_600,
        (seconds / 60) % 60,
        seconds % 60
    )
}

/// Howard Hinnant's civil-from-days algorithm (UTC, proleptic Gregorian).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (
        if month <= 2 { year + 1 } else { year },
        month as u32,
        day as u32,
    )
}

pub fn preview_window(app: &mut DuoCastApp, ctx: &egui::Context) {
    if !app.show_preview {
        return;
    }
    let mut open = app.show_preview;
    egui::Window::new("Preview sumber")
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_width(820.0)
        .frame(
            egui::Frame::NONE
                .fill(theme::PANEL)
                .stroke(Stroke::new(1.0, theme::LINE))
                .corner_radius(CornerRadius::same(theme::RADIUS_LG))
                .inner_margin(egui::Margin::same(16)),
        )
        .show(ctx, |ui| {
            ui.label(theme::muted(
                "Sumber mentah sebelum komposisi. Kanvas program memakai frame yang sama.",
            ));
            ui.add_space(8.0);
            ui.columns(2, |columns| {
                columns[0].label(theme::heading("Host · test pattern"));
                columns[0].add_space(4.0);
                let source_texture = app
                    .capture_texture
                    .as_ref()
                    .map(|texture| texture.id())
                    .or_else(|| app.shared_source_texture());
                preview::source_preview(
                    &mut columns[0],
                    16.0 / 9.0,
                    app.now,
                    false,
                    source_texture,
                );
                columns[0].add_space(4.0);
                columns[0].label(theme::muted("1920×1080 · 60 fps · warna bars + tone 1 kHz"));

                columns[1].label(theme::heading("Laptop · Agent"));
                columns[1].add_space(4.0);
                preview::source_preview(&mut columns[1], 16.0 / 9.0, app.now, true, None);
                columns[1].add_space(4.0);
                columns[1].label(theme::muted("Menunggu QUIC dan approval Host (Fase 4)."));
            });
            ui.add_space(10.0);
            widgets::separator_vertical(ui);
            ui.horizontal(|ui| {
                theme::chip(ui, "PREVIEW ONLY", theme::ACCENT, theme::ACCENT_SOFT);
                ui.label(theme::muted("Tidak ada paket yang dikirim ke jaringan."));
            });
        });
    if !open {
        app.show_preview = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_unix_time_in_utc() {
        assert_eq!(format_unix_ts(0), "1970-01-01 00:00:00");
        assert_eq!(format_unix_ts(1_700_000_000), "2023-11-14 22:13:20");
    }
}
