//! Full-screen role picker, Host studio and Agent share screens.

use egui::{
    Align, Color32, CornerRadius, FontFamily, FontId, Layout, Pos2, Rect, Stroke, StrokeKind, Vec2,
};

use duocast_audio::linear_to_db;
use duocast_core::ids::format_pair_code;
use duocast_core::layout::LayoutPreset;
use duocast_core::redact::redact_url;
use duocast_core::scene::HOST_SOURCE_ID;
use duocast_core::state::AppMode;
use duocast_core::stats::{format_kbps, total_upload_kbps};
use duocast_storage::Destination;

use crate::app::{DestinationTest, DuoCastApp, Screen, ToastKind};
use crate::preview;
use crate::theme;
use crate::widgets::{self, SourceIcon};

pub fn role_select(app: &mut DuoCastApp, ui: &mut egui::Ui) {
    let width = ui.available_width();
    ui.add_space((ui.available_height() * 0.06).clamp(12.0, 52.0));
    ui.vertical_centered(|ui| {
        ui.horizontal(|ui| {
            let total = 300.0;
            ui.add_space(((width - total) / 2.0).max(0.0));
            widgets::logo(ui, 34.0);
            ui.add_space(8.0);
            ui.label(
                egui::RichText::new("DuoCast")
                    .font(FontId::new(22.0, FontFamily::Name(theme::FAMILY_BOLD.into())))
                    .color(theme::TEXT),
            );
            theme::chip(ui, "PREVIEW GPU · FASE 3", theme::ACCENT, theme::ACCENT_SOFT);
        });
        ui.add_space(22.0);
        ui.label(
            egui::RichText::new("Dua layar. Satu studio.")
                .font(FontId::new(38.0, FontFamily::Name(theme::FAMILY_BOLD.into())))
                .color(theme::TEXT),
        );
        ui.add_space(6.0);
        ui.label(
            egui::RichText::new(
                "Tangkap layar PC dan laptop, atur dalam satu kanvas, campur audio, lalu siarkan ke beberapa tujuan.",
            )
            .font(FontId::new(14.0, FontFamily::Proportional))
            .color(theme::MUTED),
        );
        ui.add_space(28.0);

        let card_w = ((width - 24.0) / 2.0).clamp(300.0, 420.0);
        let mut choose: Option<AppMode> = None;
        ui.horizontal(|ui| {
            ui.add_space(((width - card_w * 2.0 - 16.0) / 2.0).max(0.0));
            if role_card(ui, AppMode::Host, card_w, 246.0) {
                choose = Some(AppMode::Host);
            }
            ui.add_space(16.0);
            if role_card(ui, AppMode::Agent, card_w, 246.0) {
                choose = Some(AppMode::Agent);
            }
        });
        if let Some(mode) = choose {
            app.mode = mode;
            app.screen = match mode {
                AppMode::Host => Screen::Host,
                AppMode::Agent => Screen::Agent,
            };
            if mode == AppMode::Agent && !app.agent.code_is_valid() {
                app.agent.code = crate::app::default_agent_code();
            }
        }

        ui.add_space(26.0);
        ui.horizontal(|ui| {
            let total = 430.0;
            ui.add_space(((width - total) / 2.0).max(0.0));
            theme::chip(ui, "TANPA AKUN", theme::MUTED, theme::PANEL_2);
            ui.add_space(6.0);
            theme::chip(ui, "OFFLINE-FIRST", theme::MUTED, theme::PANEL_2);
            ui.add_space(6.0);
            theme::chip(ui, "ENKRIPSI E2E", theme::SUCCESS, Color32::from_rgb(0x12, 0x2A, 0x1F));
        });
        ui.add_space(10.0);
        ui.label(theme::muted(format!(
            "v{} · Windows · UI Indonesia · dokumen di docs/",
            env!("CARGO_PKG_VERSION")
        )));
    });
}

fn role_card(ui: &mut egui::Ui, mode: AppMode, width: f32, height: f32) -> bool {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, height), egui::Sense::click());
    let hovered = response.hovered();
    let p = ui.painter();
    p.rect(
        rect,
        CornerRadius::same(theme::RADIUS_LG),
        if hovered {
            theme::PANEL_2
        } else {
            theme::PANEL
        },
        Stroke::new(1.0, if hovered { theme::ACCENT } else { theme::LINE }),
        StrokeKind::Inside,
    );

    let illo = Rect::from_min_size(
        rect.min + Vec2::new(14.0, 14.0),
        Vec2::new(width - 28.0, 92.0),
    );
    p.rect_filled(illo, CornerRadius::same(8), theme::BG);
    match mode {
        AppMode::Host => {
            let gap = 6.0;
            let pane_w = (illo.width() - gap - 20.0) / 2.0;
            let left = Rect::from_min_size(
                Pos2::new(illo.left() + 10.0, illo.top() + 12.0),
                Vec2::new(pane_w, illo.height() - 24.0),
            );
            let right = Rect::from_min_size(
                Pos2::new(left.right() + gap, illo.top() + 12.0),
                Vec2::new(pane_w, illo.height() - 24.0),
            );
            preview::paint_test_pattern(p, left, 1.6, false);
            preview::paint_agent_placeholder(p, right);
            p.circle_filled(illo.right_top() + Vec2::new(-12.0, 12.0), 4.0, theme::LIVE);
        }
        AppMode::Agent => {
            let laptop = Rect::from_center_size(
                illo.center(),
                Vec2::new(illo.width() * 0.42, illo.height() * 0.58),
            );
            p.rect_filled(
                laptop,
                CornerRadius::same(4),
                Color32::from_rgb(0x0E, 0x12, 0x1B),
            );
            p.rect_stroke(
                laptop,
                CornerRadius::same(4),
                Stroke::new(1.5, theme::LIVE),
                StrokeKind::Inside,
            );
            preview::paint_test_pattern(p, laptop.shrink(4.0), 2.2, false);
            let base = Rect::from_min_size(
                laptop.left_bottom() + Vec2::new(-10.0, 5.0),
                Vec2::new(laptop.width() + 20.0, 4.0),
            );
            p.rect_filled(base, CornerRadius::same(2), theme::MUTED);
            p.circle_filled(laptop.right_top() + Vec2::new(-9.0, 9.0), 3.5, theme::LIVE);
            // Arrow towards the host.
            let arrow_y = illo.center().y;
            p.line_segment(
                [
                    Pos2::new(laptop.right() + 18.0, arrow_y),
                    Pos2::new(illo.right() - 20.0, arrow_y),
                ],
                Stroke::new(1.5, theme::ACCENT),
            );
            p.line_segment(
                [
                    Pos2::new(illo.right() - 26.0, arrow_y - 5.0),
                    Pos2::new(illo.right() - 20.0, arrow_y),
                ],
                Stroke::new(1.5, theme::ACCENT),
            );
            p.line_segment(
                [
                    Pos2::new(illo.right() - 26.0, arrow_y + 5.0),
                    Pos2::new(illo.right() - 20.0, arrow_y),
                ],
                Stroke::new(1.5, theme::ACCENT),
            );
        }
    }

    p.text(
        rect.min + Vec2::new(18.0, 120.0),
        egui::Align2::LEFT_TOP,
        mode.description(),
        FontId::new(18.0, FontFamily::Name(theme::FAMILY_SEMIBOLD.into())),
        theme::TEXT,
    );

    let bullets = match mode {
        AppMode::Host => [
            "Capture layar + audio PC",
            "Compose dua sumber",
            "Stream ke 3 tujuan RTMP",
        ],
        AppMode::Agent => [
            "Pilih monitor atau jendela",
            "Kirim audio sistem",
            "Enkripsi end-to-end",
        ],
    };
    let mut y = 150.0;
    for bullet in bullets {
        p.circle_filled(
            Pos2::new(rect.left() + 22.0, rect.top() + y + 6.0),
            2.5,
            theme::ACCENT,
        );
        p.text(
            Pos2::new(rect.left() + 31.0, rect.top() + y),
            egui::Align2::LEFT_TOP,
            bullet,
            FontId::new(11.5, FontFamily::Proportional),
            theme::MUTED,
        );
        y += 19.0;
    }

    let cta = Rect::from_min_size(
        Pos2::new(rect.left() + 18.0, rect.bottom() - 44.0),
        Vec2::new(width - 36.0, 28.0),
    );
    p.rect_filled(
        cta,
        CornerRadius::same(6),
        if hovered {
            theme::ACCENT
        } else {
            theme::ACCENT_SOFT
        },
    );
    p.text(
        cta.center(),
        egui::Align2::CENTER_CENTER,
        if mode == AppMode::Host {
            "Mulai sebagai Host  →"
        } else {
            "Mulai berbagi  →"
        },
        FontId::new(12.0, FontFamily::Name(theme::FAMILY_SEMIBOLD.into())),
        if hovered {
            Color32::WHITE
        } else {
            theme::ACCENT
        },
    );
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response.clicked()
}

pub fn host_left(app: &mut DuoCastApp, ui: &mut egui::Ui) {
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            widgets::section_heading(ui, "Scene");
            for preset in LayoutPreset::ALL {
                if widgets::scene_card(ui, preset, app.scene.preset == preset).clicked() {
                    app.scene.apply_preset(preset);
                    app.canvas.selected = None;
                    app.mark_scene_dirty();
                }
                ui.add_space(4.0);
            }
            if app.destinations.len() < 3 {
                ui.add_space(2.0);
                ui.label(theme::muted("Tekan 1–5 untuk ganti layout."));
            }

            ui.add_space(14.0);
            widgets::section_heading(ui, "Sumber");
            let host_index = app
                .scene
                .items
                .iter()
                .position(|i| i.source_id == HOST_SOURCE_ID);
            let agent_index = app
                .scene
                .items
                .iter()
                .position(|i| i.source_id != HOST_SOURCE_ID);
            let host_subtitle = match app.capture.as_ref() {
                Some(engine) => format!(
                    "{} · {}×{}",
                    engine.monitor().name,
                    engine.monitor().width,
                    engine.monitor().height
                ),
                None => "Test pattern · capture mati".to_owned(),
            };
            if widgets::source_card(
                ui,
                "Layar PC",
                &host_subtitle,
                app.capture_active(),
                app.canvas.selected == host_index,
                theme::ACCENT,
                SourceIcon::Screen,
            )
            .clicked()
            {
                app.canvas.selected = host_index;
            }
            ui.add_space(4.0);
            let agent_live = app.agent_remote_live();
            let agent_subtitle = if agent_live {
                "Agent live · H.264".to_owned()
            } else {
                "Menunggu koneksi Agent".to_owned()
            };
            if widgets::source_card(
                ui,
                "Laptop",
                &agent_subtitle,
                agent_live,
                app.canvas.selected == agent_index,
                theme::MUTED,
                SourceIcon::Laptop,
            )
            .clicked()
            {
                app.canvas.selected = agent_index;
            }

            ui.add_space(10.0);
            widgets::section_heading(ui, "Capture layar");
            if app.monitors.is_empty() {
                ui.label(theme::muted(
                    "Capture layar Windows tersedia di build Windows.",
                ));
            } else {
                ui.add_enabled_ui(!app.capture_active(), |ui| {
                    let selected = app
                        .monitors
                        .get(app.selected_monitor)
                        .map(|monitor| {
                            format!("{} · {}×{}", monitor.name, monitor.width, monitor.height)
                        })
                        .unwrap_or_else(|| "Tidak ada monitor".to_owned());
                    ui.horizontal(|ui| {
                        egui::ComboBox::from_id_salt("host_monitor")
                            .selected_text(selected)
                            .width(132.0)
                            .show_ui(ui, |ui| {
                                for monitor in &app.monitors {
                                    ui.selectable_value(
                                        &mut app.selected_monitor,
                                        monitor.index,
                                        format!(
                                            "{} · {}×{}",
                                            monitor.name, monitor.width, monitor.height
                                        ),
                                    );
                                }
                            });
                        if !app.capture_active()
                            && ui
                                .add(
                                    egui::Button::new(theme::small("Mulai"))
                                        .fill(theme::ACCENT)
                                        .stroke(Stroke::new(1.0, theme::ACCENT)),
                                )
                                .clicked()
                        {
                            app.start_capture();
                        }
                    });
                });
                if app.capture_active() {
                    if ui
                        .add(
                            egui::Button::new(theme::small("Hentikan capture"))
                                .fill(theme::PANEL_2)
                                .stroke(Stroke::new(1.0, theme::LIVE)),
                        )
                        .clicked()
                    {
                        app.stop_capture();
                    }
                    if app.capture_stalled {
                        ui.label(
                            egui::RichText::new(
                                "Frame tidak datang. Coba hentikan lalu mulai lagi.",
                            )
                            .font(FontId::new(10.5, FontFamily::Proportional))
                            .color(theme::WARNING),
                        );
                    }
                }
            }

            ui.add_space(14.0);
            widgets::section_heading(ui, "Pairing");
            egui::Frame::NONE
                .fill(theme::PANEL_2)
                .corner_radius(CornerRadius::same(6))
                .inner_margin(egui::Margin::same(10))
                .show(ui, |ui| {
                    let host_info = app
                        .host_link
                        .as_ref()
                        .map(|link| (link.room_id.clone(), link.pair_code.clone()));
                    if let Some((room_id, pair_code)) = host_info {
                        ui.label(theme::muted("Room"));
                        ui.label(theme::mono(room_id));
                        ui.add_space(3.0);
                        ui.label(theme::muted("Kode pairing"));
                        ui.label(egui::RichText::new(format_pair_code(&pair_code)).font(
                            FontId::new(20.0, FontFamily::Name(theme::FAMILY_MONO_BOLD.into())),
                        ));
                        if let Some(addr) = app.host_listen_addr.clone() {
                            ui.label(theme::muted(format!("UDP {addr}")));
                        }
                        let remaining = duocast_session::PAIRING_TTL
                            .saturating_sub(app.host_started_at.elapsed());
                        if remaining.is_zero() && app.host_trusted_peer {
                            ui.label(theme::muted(
                                "Kode kedaluwarsa · sesi trusted tetap bisa reconnect",
                            ));
                        } else {
                            ui.label(theme::muted(format!(
                                "Kode berlaku {}:{:02}",
                                remaining.as_secs() / 60,
                                remaining.as_secs() % 60
                            )));
                        }
                        ui.add_space(6.0);
                        if let Some(pair) = app.pending_pair.clone() {
                            ui.label(theme::body(format!("{} minta izin", pair.device)));
                            ui.label(theme::muted(format!("{} · {}", pair.platform, pair.remote)));
                            ui.label(theme::mono(format!("SAS {}", pair.sas)));
                            ui.horizontal(|ui| {
                                if ui
                                    .add(
                                        egui::Button::new(theme::small("Setujui"))
                                            .fill(theme::ACCENT)
                                            .stroke(Stroke::new(1.0, theme::ACCENT)),
                                    )
                                    .clicked()
                                {
                                    app.approve_pair(true);
                                }
                                if ui
                                    .add(
                                        egui::Button::new(theme::small("Tolak"))
                                            .fill(theme::PANEL_3)
                                            .stroke(Stroke::new(1.0, theme::LINE)),
                                    )
                                    .clicked()
                                {
                                    app.approve_pair(false);
                                }
                            });
                        } else if app.agent_remote_live() {
                            theme::chip(
                                ui,
                                "AGENT LIVE",
                                theme::SUCCESS,
                                Color32::from_rgb(0x12, 0x2A, 0x1F),
                            );
                        } else {
                            ui.label(theme::muted("Menunggu Agent menyambung…"));
                        }
                        if app.agent_remote_live()
                            && (app.host_rtt_ms.is_some() || app.host_peer_stats.is_some())
                        {
                            let mut parts = Vec::new();
                            if let Some(rtt) = app.host_rtt_ms {
                                parts.push(format!("RTT {rtt} ms"));
                            }
                            if let Some((bitrate, fps)) = app.host_peer_stats {
                                parts.push(format!("{:.1} Mbps", bitrate as f32 / 1000.0));
                                parts.push(format!("{fps:.1} fps"));
                            }
                            if let Some(target) = app.host_target_kbps {
                                parts.push(format!("target {:.1} Mbps", target as f32 / 1000.0));
                            }
                            if app.mix_levels.rms > 0.000_01 {
                                parts.push(format!(
                                    "mix {:.0} dB",
                                    linear_to_db(app.mix_levels.rms)
                                ));
                            }
                            if app.remote_audio_levels.rms > 0.000_01 {
                                parts.push(format!(
                                    "laptop audio {:.0} dB",
                                    linear_to_db(app.remote_audio_levels.rms)
                                ));
                            }
                            if let Some(skew) = app.host_av_skew_us {
                                parts.push(format!("AV {:+.0} ms", skew as f64 / 1000.0));
                            }
                            ui.label(theme::muted(parts.join(" · ")));
                        }
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            if ui
                                .add(
                                    egui::Button::new(theme::small("Kode baru"))
                                        .fill(theme::ACCENT_SOFT)
                                        .stroke(Stroke::new(1.0, theme::ACCENT)),
                                )
                                .clicked()
                            {
                                app.stop_host_pairing();
                                app.start_host_pairing();
                            }
                            if ui
                                .add(
                                    egui::Button::new(theme::small("Hentikan pairing"))
                                        .fill(theme::PANEL_3)
                                        .stroke(Stroke::new(1.0, theme::LINE)),
                                )
                                .clicked()
                            {
                                app.stop_host_pairing();
                            }
                        });
                    } else {
                        ui.label(theme::body("Bagikan alamat IP + kode ke laptop."));
                        ui.add_space(2.0);
                        ui.label(theme::muted(
                            "Agent menyambung lewat QUIC UDP 47800. Persetujuan tetap di Host.",
                        ));
                        ui.add_space(6.0);
                        if ui
                            .add(
                                egui::Button::new(theme::small("Mulai pairing"))
                                    .fill(theme::ACCENT_SOFT)
                                    .stroke(Stroke::new(1.0, theme::ACCENT)),
                            )
                            .clicked()
                        {
                            app.start_host_pairing();
                        }
                        ui.add_space(4.0);
                        ui.label(theme::muted(app.link_status.clone()));
                    }
                });
        });
}

pub fn host_right(app: &mut DuoCastApp, ui: &mut egui::Ui) {
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                widgets::section_heading(ui, "Audio");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let mut limiter = app.config.audio.master_limiter;
                    if ui.checkbox(&mut limiter, theme::muted("Limiter")).changed() {
                        app.config.audio.master_limiter = limiter;
                        app.mark_config_dirty();
                    }
                });
            });

            let time = app.now as f32;
            let live = app.capture_active();
            let levels = app.audio_levels;
            let mut changed = false;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let mic_level = if live { levels.mic } else { level(time, 0.0, 0.7) };
                let pc_level = if live { levels.system } else { level(time, 1.7, 0.55) };
                let laptop_level = if live {
                    app.remote_audio_levels.peak
                } else {
                    level(time, 3.1, 0.0)
                };
                changed |= widgets::mixer_channel(
                    ui,
                    "Mic",
                    theme::ACCENT,
                    &mut app.config.audio.mic_gain_db,
                    &mut app.config.audio.mic_muted,
                    mic_level,
                );
                changed |= widgets::mixer_channel(
                    ui,
                    "PC",
                    theme::SUCCESS,
                    &mut app.config.audio.pc_gain_db,
                    &mut app.config.audio.pc_muted,
                    pc_level,
                );
                changed |= widgets::mixer_channel(
                    ui,
                    "Laptop",
                    Color32::from_rgb(0x8E, 0x9B, 0xB5),
                    &mut app.config.audio.laptop_gain_db,
                    &mut app.config.audio.laptop_muted,
                    laptop_level,
                );
            });
            if changed {
                app.mark_config_dirty();
            }
            if live {
                let remote = if app.remote_audio_levels.rms > 0.000_01 {
                    format!(
                        "Meter live WASAPI + audio laptop {:.0} dB · mix {:.0} dB.",
                        linear_to_db(app.remote_audio_levels.rms),
                        linear_to_db(app.mix_levels.rms.max(1e-6))
                    )
                } else {
                    "Meter live WASAPI · laptop menunggu Agent.".to_owned()
                };
                ui.label(theme::muted(remote));
                if !app.audio_levels.mic_active {
                    ui.label(
                        egui::RichText::new("Mikrofon belum aktif; izin atau perangkat mic tidak tersedia.")
                            .font(FontId::new(10.5, FontFamily::Proportional))
                            .color(theme::WARNING),
                    );
                }
            } else {
                ui.label(theme::muted("Meter pratinjau memakai test tone 1 kHz."));
            }

            ui.add_space(12.0);
            ui.horizontal(|ui| {
                widgets::section_heading(ui, "Output");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let add = ui.add_enabled(
                        app.destinations.len() < 3,
                        egui::Button::new(theme::small("+ Tujuan"))
                            .fill(theme::PANEL_2)
                            .stroke(Stroke::new(1.0, theme::LINE)),
                    );
                    if add.clicked() {
                        app.open_destination_editor(None);
                    }
                    ui.label(theme::muted(format!("{}/3", app.destinations.len())));
                });
            });

            if app.destinations.is_empty() {
                widgets::empty_state(
                    ui,
                    "Belum ada tujuan",
                    "Tambahkan YouTube, Twitch, atau RTMP kustom. Satu encode dipakai untuk semua tujuan.",
                );
                if ui.add(theme::ghost_button("Tambah tujuan RTMP")).clicked() {
                    app.open_destination_editor(None);
                }
            } else {
                let mut toggle: Option<(String, bool)> = None;
                let mut edit: Option<Destination> = None;
                let mut test: Option<String> = None;
                for destination in &app.destinations {
                    let result = app.destination_tests.get(&destination.id);
                    if output_row(
                        ui,
                        destination,
                        result,
                        &mut toggle,
                        &mut edit,
                        &mut test,
                    ) {
                        // handled below
                    }
                }
                if let Some((id, enabled)) = toggle
                    && let Some(destination) = app.destinations.iter_mut().find(|d| d.id == id) {
                        destination.enabled = enabled;
                        let snapshot = destination.clone();
                        if let Some(db) = &mut app.db
                            && let Err(err) = db.upsert_destination(&snapshot) {
                                app.toast(format!("Output gagal disimpan: {err}"), ToastKind::Error);
                            }
                    }
                if let Some(destination) = edit {
                    app.open_destination_editor(Some(&destination));
                }
                if let Some(id) = test
                    && let Some(destination) =
                        app.destinations.iter().find(|d| d.id == id).cloned()
                {
                    app.start_destination_test(&destination);
                }
            }

            ui.add_space(6.0);
            let active = app.enabled_output_count();
            let total = total_upload_kbps(app.config.canvas.bitrate_kbps, active);
            ui.label(
                egui::RichText::new(if active == 0 {
                    "Tidak ada output aktif.".to_owned()
                } else {
                    format!("Total upload {} · {} tujuan", format_kbps(total), active)
                })
                .font(FontId::new(10.5, FontFamily::Monospace))
                .color(if active > 2 { theme::WARNING } else { theme::MUTED }),
            );

            if !app.live_status.outputs.is_empty() {
                ui.add_space(8.0);
                for output in &app.live_status.outputs {
                    let color = if output.live {
                        theme::SUCCESS
                    } else if output.fatal {
                        theme::LIVE
                    } else {
                        theme::WARNING
                    };
                    ui.horizontal(|ui| {
                        theme::status_dot(ui, color, 6.0);
                        ui.label(theme::small(&output.label));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if let Some(error) = &output.last_error {
                                ui.label(
                                    egui::RichText::new("gagal")
                                        .font(FontId::new(10.5, FontFamily::Monospace))
                                        .color(theme::LIVE),
                                )
                                .on_hover_text(error);
                            } else if output.live {
                                ui.label(theme::muted(format!(
                                    "{} · {} frame{}",
                                    output.encoder,
                                    output.frames,
                                    if output.recovered { " · pemulihan" } else { "" }
                                )));
                            } else if output.frames > 0 {
                                ui.label(theme::muted(format!(
                                    "selesai · {} frame",
                                    output.frames
                                )));
                            } else {
                                ui.label(theme::muted("menunggu"));
                            }
                        });
                    });
                }
            }

            ui.add_space(14.0);
            widgets::section_heading(ui, "Rekaman");
            egui::Frame::NONE
                .fill(theme::PANEL_2)
                .corner_radius(CornerRadius::same(6))
                .inner_margin(egui::Margin::same(10))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let mut enabled = app.config.recording.enabled;
                        if ui.checkbox(&mut enabled, theme::body("Rekam sesi")).changed() {
                            app.config.recording.enabled = enabled;
                            app.mark_config_dirty();
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            egui::ComboBox::from_id_salt("rec_format")
                                .selected_text(match app.config.recording.format {
                                    duocast_core::config::RecordingFormat::Mkv => "MKV",
                                    duocast_core::config::RecordingFormat::Mp4 => "MP4",
                                })
                                .width(70.0)
                                .show_ui(ui, |ui| {
                                    for (format, label) in [
                                        (duocast_core::config::RecordingFormat::Mkv, "MKV"),
                                        (duocast_core::config::RecordingFormat::Mp4, "MP4"),
                                    ] {
                                        if ui
                                            .selectable_value(&mut app.config.recording.format, format, label)
                                            .clicked()
                                        {
                                            app.mark_config_dirty();
                                        }
                                    }
                                });
                        });
                    });
                    ui.label(theme::muted(match &app.config.recording.directory {
                        Some(path) => path.display().to_string(),
                        None => app.paths.recordings_dir.display().to_string(),
                    }));
                    ui.label(theme::muted("Rekaman memakai encoder yang sama dan ditulis saat Go Live."));
                });
        });
}

fn output_row(
    ui: &mut egui::Ui,
    destination: &Destination,
    test: Option<&DestinationTest>,
    toggle: &mut Option<(String, bool)>,
    edit: &mut Option<Destination>,
    test_clicked: &mut Option<String>,
) -> bool {
    let mut row_changed = false;
    egui::Frame::NONE
        .fill(theme::PANEL_2)
        .corner_radius(CornerRadius::same(6))
        .inner_margin(egui::Margin::same(9))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let color = match destination.platform.as_str() {
                    "youtube" => theme::LIVE,
                    "twitch" => Color32::from_rgb(0x91, 0x44, 0xF5),
                    _ => theme::ACCENT,
                };
                theme::status_dot(ui, color, 7.0);
                ui.label(theme::heading(&destination.name));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let mut enabled = destination.enabled;
                    if ui.checkbox(&mut enabled, "").changed() {
                        *toggle = Some((destination.id.clone(), enabled));
                        row_changed = true;
                    }
                    if ui
                        .add(
                            egui::Button::new(theme::small("Atur"))
                                .fill(theme::PANEL_2)
                                .stroke(Stroke::NONE),
                        )
                        .clicked()
                    {
                        *edit = Some(destination.clone());
                        row_changed = true;
                    }
                    if test.is_some_and(|test| test.receiver.is_some()) {
                        ui.label(theme::muted("tes…"));
                    } else if let Some(result) = test.and_then(|test| test.result.as_ref()) {
                        match result {
                            Ok(probe) => {
                                ui.label(
                                    egui::RichText::new(format!("TCP {} ms", probe.latency_ms))
                                        .font(FontId::new(10.5, FontFamily::Monospace))
                                        .color(theme::SUCCESS),
                                )
                                .on_hover_text(format!(
                                    "{}{}; TCP only, tidak publish",
                                    probe.address,
                                    if probe.secure {
                                        " (TLS belum diuji)"
                                    } else {
                                        ""
                                    }
                                ));
                            }
                            Err(error) => {
                                ui.label(
                                    egui::RichText::new("gagal")
                                        .font(FontId::new(10.5, FontFamily::Monospace))
                                        .color(theme::LIVE),
                                )
                                .on_hover_text(error);
                            }
                        }
                    } else if ui
                        .add(
                            egui::Button::new(theme::small("Tes"))
                                .fill(theme::PANEL_2)
                                .stroke(Stroke::new(1.0, theme::LINE)),
                        )
                        .clicked()
                    {
                        *test_clicked = Some(destination.id.clone());
                        row_changed = true;
                    }
                });
            });
            ui.label(theme::muted(redact_url(&destination.rtmp_url)));
            ui.horizontal(|ui| {
                theme::chip(
                    ui,
                    if destination.enabled {
                        "SIAP"
                    } else {
                        "NONAKTIF"
                    },
                    if destination.enabled {
                        theme::SUCCESS
                    } else {
                        theme::MUTED
                    },
                    if destination.enabled {
                        Color32::from_rgb(0x12, 0x2A, 0x1F)
                    } else {
                        theme::PANEL_3
                    },
                );
                ui.label(theme::muted("stream key di keychain"));
            });
        });
    ui.add_space(4.0);
    row_changed
}

fn level(time: f32, phase: f32, scale: f32) -> f32 {
    if scale <= 0.0 {
        return 0.0;
    }
    let wave = (time * 2.4 + phase).sin() * 0.5 + 0.5;
    (0.10 + wave * 0.62 * scale).clamp(0.0, 0.98)
}

pub fn host_center(app: &mut DuoCastApp, ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        ui.label(theme::panel_heading("Program"));
        theme::chip(ui, "16:9", theme::MUTED, theme::PANEL_2);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui
                .add(
                    egui::Button::new(theme::small("Reset layout"))
                        .fill(theme::PANEL_2)
                        .stroke(Stroke::new(1.0, theme::LINE)),
                )
                .clicked()
            {
                app.scene.apply_preset(app.scene.preset);
                app.mark_scene_dirty();
            }
            let mut safe = app.canvas.safe_area;
            if ui.checkbox(&mut safe, theme::muted("Safe area")).changed() {
                app.canvas.safe_area = safe;
            }
            if app.capture_active() {
                if ui
                    .add(
                        egui::Button::new(theme::small("Stop capture"))
                            .fill(theme::PANEL_2)
                            .stroke(Stroke::new(1.0, theme::LIVE)),
                    )
                    .clicked()
                {
                    app.stop_capture();
                }
            } else if ui
                .add(
                    egui::Button::new(theme::small("Mulai capture"))
                        .fill(theme::ACCENT_SOFT)
                        .stroke(Stroke::new(1.0, theme::ACCENT)),
                )
                .clicked()
            {
                app.start_capture();
            }
            ui.label(theme::muted("Zoom · Fit"));
        });
    });
    ui.add_space(6.0);

    if let Some(error) = app.banner.clone() {
        error_banner(ui, &error, || {});
        if ui.small_button("Tutup").clicked() {
            app.clear_error();
        }
        ui.add_space(6.0);
    }
    if !app.preview_notice_dismissed && !app.capture_active() && app.live.is_none() {
        egui::Frame::NONE
            .fill(Color32::from_rgb(0x14, 0x20, 0x36))
            .stroke(Stroke::new(1.0, theme::ACCENT_SOFT))
            .corner_radius(CornerRadius::same(6))
            .inner_margin(egui::Margin::symmetric(12, 8))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    theme::status_dot(ui, theme::ACCENT, 6.0);
                    ui.label(theme::body(
                        "Preview aktif: kanvas, layout, scene, dan pengaturan siap dipakai.",
                    ));
                });
                ui.label(theme::muted(
                    "Mulai capture untuk layar PC, sambungkan Agent lewat QUIC, lalu Go Live untuk H.264/AAC dan rekaman. RTMP nyata menunggu stream key.",
                ));
                ui.horizontal(|ui| {
                    if ui
                        .add(egui::Button::new(theme::small("Mengerti")).fill(theme::PANEL_2).stroke(Stroke::NONE))
                        .clicked()
                    {
                        app.preview_notice_dismissed = true;
                    }
                });
            });
        ui.add_space(6.0);
    }

    let capture = app.capture_frame_size.and_then(|(width, height)| {
        app.capture_texture.as_ref().map(|texture| {
            (
                texture,
                duocast_core::layout::Size::new(width as f32, height as f32),
            )
        })
    });
    let ui_fps = app.ui_fps();
    let capture_live = app.capture_active();
    let sources = preview::CanvasSources {
        live: capture_live,
        agent_live: app.agent_remote_live(),
        capture,
        program_texture: app.program_texture_id,
    };
    let outcome = preview::program_canvas(
        ui,
        &mut app.scene,
        &mut app.canvas,
        app.now,
        ui_fps,
        sources,
    );
    if outcome.commit {
        app.mark_scene_dirty();
    }

    ui.add_space(8.0);
    ui.horizontal(|ui| {
        if app.capture_active() {
            if app.capture_stalled {
                theme::chip(
                    ui,
                    "CAPTURE STALLED",
                    theme::WARNING,
                    Color32::from_rgb(0x2A, 0x22, 0x13),
                );
            } else {
                theme::chip(
                    ui,
                    if app.capture_shared {
                        "LIVE CAPTURE · GPU"
                    } else {
                        "LIVE CAPTURE"
                    },
                    theme::SUCCESS,
                    Color32::from_rgb(0x12, 0x2A, 0x1F),
                );
            }
            if let Some(engine) = app.capture.as_ref() {
                let suffix = if app.capture_fps > 0.0 {
                    format!(
                        " · {:.0} fps {}",
                        app.capture_fps,
                        if app.capture_shared { "GPU" } else { "CPU" }
                    )
                } else {
                    String::new()
                };
                ui.label(theme::muted(format!(
                    "{} · {}×{}{suffix}",
                    engine.monitor().name,
                    engine.monitor().width,
                    engine.monitor().height
                )));
            }
        } else {
            theme::chip(
                ui,
                "TEST PATTERN",
                theme::SUCCESS,
                Color32::from_rgb(0x12, 0x2A, 0x1F),
            );
        }
        if app.agent_remote_live() {
            theme::chip(
                ui,
                "AGENT LIVE",
                theme::SUCCESS,
                Color32::from_rgb(0x12, 0x2A, 0x1F),
            );
        } else {
            theme::chip(ui, "AGENT OFFLINE", theme::MUTED, theme::PANEL_2);
        }
        if let Some(index) = app.canvas.selected
            && let Some(item) = app.scene.items.get(index)
        {
            ui.label(theme::muted(format!(
                "{} · {}×{} @ {},{}",
                if item.source_id == HOST_SOURCE_ID {
                    "Host"
                } else {
                    "Laptop"
                },
                item.w,
                item.h,
                item.x,
                item.y
            )));
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let active = app.enabled_output_count();
            let total = total_upload_kbps(app.config.canvas.bitrate_kbps, active);
            ui.label(
                egui::RichText::new(if active == 0 {
                    "Belum ada output aktif".to_owned()
                } else {
                    format!("Upload total {}", format_kbps(total))
                })
                .font(FontId::new(11.0, FontFamily::Monospace))
                .color(if active > 2 {
                    theme::WARNING
                } else {
                    theme::MUTED
                }),
            );
        });
    });

    ui.add_space(6.0);
    egui::Frame::NONE
        .fill(theme::PANEL)
        .stroke(Stroke::new(1.0, theme::LINE))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(egui::Margin::symmetric(10, 7))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(theme::muted("Kanvas"));
                ui.label(theme::mono(format!(
                    "{}×{}",
                    app.scene.canvas.width, app.scene.canvas.height
                )));
                widgets::separator_vertical(ui);
                ui.label(theme::muted("Pacing"));
                ui.label(theme::mono(format!("{} fps", app.config.canvas.fps)));
                widgets::separator_vertical(ui);
                ui.label(theme::muted("Source"));
                ui.label(theme::mono(if app.capture_active() {
                    if app.capture_shared {
                        "WGC · shared"
                    } else {
                        "WGC · live"
                    }
                } else {
                    "test pattern"
                }));
                widgets::separator_vertical(ui);
                ui.label(theme::muted("Bitrate"));
                ui.label(theme::mono(format_kbps(app.config.canvas.bitrate_kbps)));
            });
        });
}

fn error_banner(ui: &mut egui::Ui, error: &duocast_core::error::UiError, _on_retry: impl FnOnce()) {
    egui::Frame::NONE
        .fill(Color32::from_rgb(0x2A, 0x16, 0x18))
        .stroke(Stroke::new(1.0, theme::DANGER))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(egui::Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                theme::status_dot(ui, theme::DANGER, 7.0);
                ui.vertical(|ui| {
                    ui.label(theme::heading(error.title()));
                    ui.label(theme::muted(&error.detail));
                    ui.label(theme::muted(error.next_step()));
                });
            });
        });
}

pub fn agent(app: &mut DuoCastApp, ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.label(theme::title("Bagikan layar laptop"));
            ui.label(theme::muted(
                "Pilih sumber, lalu sambungkan ke Host dengan kode 6 digit. Indikator merah selalu terlihat saat capture aktif.",
            ));
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            theme::chip(ui, "AGENT", theme::LIVE, Color32::from_rgb(0x2A, 0x16, 0x18));
        });
    });
    ui.add_space(12.0);

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
    ui.columns(2, |columns| {
        egui::Frame::NONE
            .fill(theme::PANEL)
            .stroke(Stroke::new(1.0, theme::LINE))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(egui::Margin::same(12))
            .show(&mut columns[0], |ui| {
                ui.horizontal(|ui| {
                    widgets::section_heading(ui, "Sumber layar");
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if app.capture_active() {
                            theme::chip(
                                ui,
                                "LIVE CAPTURE",
                                theme::SUCCESS,
                                Color32::from_rgb(0x12, 0x2A, 0x1F),
                            );
                        } else {
                            theme::chip(
                                ui,
                                "TEST PATTERN",
                                theme::SUCCESS,
                                Color32::from_rgb(0x12, 0x2A, 0x1F),
                            );
                        }
                    });
                });
                let aspect = app
                    .capture_frame_size
                    .map(|(width, height)| width as f32 / height as f32)
                    .unwrap_or(16.0 / 9.0);
                let source_texture = app
                    .capture_texture
                    .as_ref()
                    .map(|texture| texture.id())
                    .or_else(|| app.shared_source_texture());
                preview::source_preview(ui, aspect, app.now, false, source_texture);
            });

        columns[0].add_space(8.0);
        egui::Frame::NONE
            .fill(theme::PANEL)
            .stroke(Stroke::new(1.0, theme::LINE))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(egui::Margin::same(12))
            .show(&mut columns[0], |ui| {
                ui.horizontal(|ui| {
                    ui.label(theme::muted("Monitor"));
                    ui.add_enabled_ui(!app.capture_active(), |ui| {
                        let selected = app
                            .monitors
                            .get(app.selected_monitor)
                            .map(|monitor| monitor.name.clone())
                            .unwrap_or_else(|| "Tidak ada monitor".to_owned());
                        egui::ComboBox::from_id_salt("agent_monitor")
                            .selected_text(selected)
                            .width(150.0)
                            .show_ui(ui, |ui| {
                                for monitor in &app.monitors {
                                    ui.selectable_value(
                                        &mut app.selected_monitor,
                                        monitor.index,
                                        monitor.name.clone(),
                                    );
                                }
                            });
                    });
                });
                if app.monitors.is_empty() {
                    ui.label(theme::muted("Capture layar Windows tersedia di build Windows."));
                } else if app.capture_active() {
                    if ui.add(theme::ghost_button("Hentikan capture")).clicked() {
                        app.stop_capture();
                    }
                } else if ui.add(theme::accent_button("Mulai capture layar")).clicked() {
                    app.start_capture();
                }
                if app.capture_active() {
                    ui.label(theme::muted(
                        "Indikator merah aktif. Di Fase 4 media baru dikirim setelah Host menyetujui.",
                    ));
                }
                ui.add_space(8.0);
                egui::Frame::NONE
                    .fill(theme::PANEL_2)
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(egui::Margin::same(10))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            theme::status_dot(
                                ui,
                                if app.capture_active() {
                                    theme::LIVE
                                } else {
                                    theme::MUTED
                                },
                                7.0,
                            );
                            ui.label(theme::body(if app.capture_active() {
                                "Layar sedang ditangkap"
                            } else {
                                "Indikator capture"
                            }));
                        });
                        ui.label(theme::muted(if app.capture_active() {
                            "Capture aktif secara lokal. Host tetap harus menyetujui sebelum media dikirim di Fase 4."
                        } else {
                            "Indikator merah dan tray muncul selama capture aktif. Agent tidak mengirim layar sebelum Host menyetujui."
                        }));
                    });
            });

        columns[1].add_space(0.0);
        egui::Frame::NONE
            .fill(theme::PANEL)
            .stroke(Stroke::new(1.0, theme::LINE))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(egui::Margin::same(12))
            .show(&mut columns[1], |ui| {
                widgets::section_heading(ui, "Audio");
                ui.checkbox(&mut app.agent.system_audio, theme::body("Audio sistem laptop"));
                ui.checkbox(&mut app.agent.microphone, theme::body("Mikrofon laptop"));
                ui.label(theme::muted("Audio dikirim sebagai Opus 48 kHz stereo."));

                ui.add_space(12.0);
                widgets::section_heading(ui, "Koneksi ke Host");
                ui.label(theme::muted("Alamat Host (IP:port)"));
                let address = ui.add(
                    egui::TextEdit::singleline(&mut app.agent.host_addr)
                        .font(FontId::new(13.0, FontFamily::Monospace))
                        .desired_width(f32::INFINITY)
                        .hint_text("192.168.1.10:47800"),
                );
                if address.changed() {
                    app.agent.host_room = None;
                }
                ui.horizontal(|ui| {
                    if app.discovering {
                        ui.spinner();
                        ui.label(theme::muted("Mencari Host di LAN…"));
                    } else if ui
                        .add(
                            egui::Button::new(theme::small("Cari Host LAN"))
                                .fill(theme::PANEL_3)
                                .stroke(Stroke::new(1.0, theme::LINE)),
                        )
                        .clicked()
                    {
                        app.start_discovery();
                    }
                    if let Some(room) = app.agent.host_room.clone() {
                        ui.label(theme::muted(format!("Room {room}")));
                    }
                });
                let discovered = app.discovered_hosts.clone();
                if !discovered.is_empty() {
                    egui::Frame::NONE
                        .fill(theme::PANEL_2)
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(egui::Margin::same(8))
                        .show(ui, |ui| {
                            ui.label(theme::muted("Host ditemukan"));
                            for host in discovered {
                                let label = if host.host.is_empty() {
                                    host.instance.clone()
                                } else {
                                    format!("{} · {}", host.host, host.addr)
                                };
                                let width = ui.available_width();
                                if ui
                                    .add(
                                        egui::Button::new(theme::small(label))
                                            .fill(theme::PANEL_3)
                                            .stroke(Stroke::new(1.0, theme::LINE))
                                            .min_size(Vec2::new(width, 0.0)),
                                    )
                                    .clicked()
                                {
                                    app.select_discovered(&host);
                                }
                            }
                        });
                }
                ui.add_space(4.0);
                ui.label(theme::muted("Kode pairing"));
                let response = ui.add(
                    egui::TextEdit::singleline(&mut app.agent.code)
                        .font(FontId::new(22.0, FontFamily::Name(theme::FAMILY_MONO_BOLD.into())))
                        .align(egui::Align2::CENTER_CENTER)
                        .desired_width(f32::INFINITY)
                        .char_limit(9)
                        .hint_text("000 000"),
                );
                if response.changed() {
                    app.agent.code.retain(|c| c.is_ascii_digit() || c == ' ' || c == '-');
                }
                ui.add_space(4.0);
                if app.agent_link.is_some() {
                    if let Some(sas) = app.agent_link_sas.clone() {
                        theme::chip(
                            ui,
                            "TERSAMBUNG",
                            theme::SUCCESS,
                            Color32::from_rgb(0x12, 0x2A, 0x1F),
                        );
                        ui.label(theme::mono(format!("SAS {sas}")));
                        if let Some(rtt) = app.agent_rtt_ms {
                            ui.label(theme::muted(format!("RTT {rtt} ms")));
                        }
                        if let Some(kbps) = app.agent_bitrate_kbps {
                            ui.label(theme::muted(format!(
                                "Bitrate {:.1} Mbps",
                                kbps as f32 / 1000.0
                            )));
                        }
                        if let Some(fingerprint) = app.agent_fingerprint.as_deref() {
                            let short = if fingerprint.len() > 12 {
                                format!("{}…", &fingerprint[..12])
                            } else {
                                fingerprint.to_owned()
                            };
                            ui.label(theme::muted(format!(
                                "TLS {} · {short}",
                                if app.agent_tls_pinned {
                                    "pinned"
                                } else {
                                    "TOFU"
                                }
                            )));
                        }
                    } else {
                        theme::chip(
                            ui,
                            "MENYAMBUNG…",
                            theme::WARNING,
                            Color32::from_rgb(0x2A, 0x22, 0x13),
                        );
                    }
                    ui.label(theme::muted(app.link_status.clone()));
                    if ui.add(theme::accent_button("Putuskan")).clicked() {
                        app.disconnect_agent();
                    }
                } else {
                    let can_connect =
                        app.agent.code_is_valid() && !app.agent.host_addr.trim().is_empty();
                    let button = if can_connect {
                        theme::accent_button("Sambung ke Host")
                    } else {
                        egui::Button::new(theme::muted("Sambung ke Host"))
                            .fill(theme::PANEL_3)
                            .stroke(Stroke::new(1.0, theme::LINE))
                            .corner_radius(CornerRadius::same(theme::RADIUS_SM))
                    };
                    if ui.add_enabled(can_connect, button).clicked() {
                        app.connect_agent();
                    }
                    if !app.agent.code_is_valid() {
                        ui.label(theme::muted("Masukkan 6 digit kode dari Host."));
                    }
                    ui.label(theme::muted("Relay (opsional): ".to_owned() + &app.config.network.relay_url));
                }

                ui.add_space(12.0);
                egui::Frame::NONE
                    .fill(theme::PANEL_2)
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(egui::Margin::same(10))
                    .show(ui, |ui| {
                        ui.label(theme::heading("Yang sudah aktif"));
                        for line in [
                            "Model scene + layout 16:9",
                            "QUIC transport + pairing + SAS",
                            "Zero-copy GPU capture + compositor",
                            "Test pattern video + tone 1 kHz",
                        ] {
                            ui.horizontal(|ui| {
                                theme::status_dot(ui, theme::SUCCESS, 5.0);
                                ui.label(theme::muted(line));
                            });
                        }
                    });

                ui.add_space(10.0);
                ui.label(theme::muted(
                    "Frame H.264 dikirim setelah Host menyetujui.",
                ));
            });
    });
        });
}
