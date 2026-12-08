//! Reusable studio widgets.

use egui::{
    Align2, Color32, CornerRadius, FontFamily, FontId, Rect, Response, Sense, Stroke, StrokeKind,
    Ui, Vec2,
};

use duocast_core::layout::{CanvasSize, LayoutPreset};
use duocast_core::state::AppMode;

use crate::theme;

pub fn logo(ui: &mut Ui, size: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(7), theme::ACCENT);
    let pad = size * 0.20;
    let screen_h = size * 0.30;
    let left = Rect::from_min_size(
        rect.min + Vec2::new(pad, pad),
        Vec2::new(size * 0.30, screen_h),
    );
    let right = Rect::from_min_size(
        rect.min + Vec2::new(size * 0.47, pad + size * 0.12),
        Vec2::new(size * 0.30, screen_h),
    );
    p.rect_filled(left, CornerRadius::same(2), Color32::WHITE);
    p.rect_filled(right, CornerRadius::same(2), Color32::from_white_alpha(220));
    p.circle_filled(
        rect.right_top() + Vec2::new(-size * 0.17, size * 0.17),
        size * 0.055,
        theme::LIVE,
    );
}

pub fn mode_switch(ui: &mut Ui, mode: &mut AppMode) -> bool {
    let mut changed = false;
    egui::Frame::NONE
        .fill(theme::PANEL_2)
        .stroke(Stroke::new(1.0, theme::LINE))
        .corner_radius(CornerRadius::same(7))
        .inner_margin(egui::Margin::same(2))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                if segment(ui, "Host", *mode == AppMode::Host).clicked() {
                    *mode = AppMode::Host;
                    changed = true;
                }
                if segment(ui, "Agent", *mode == AppMode::Agent).clicked() {
                    *mode = AppMode::Agent;
                    changed = true;
                }
            });
        });
    changed
}

fn segment(ui: &mut Ui, text: &str, selected: bool) -> Response {
    ui.add(
        egui::Button::new(
            egui::RichText::new(text)
                .font(FontId::new(
                    11.5,
                    FontFamily::Name(theme::FAMILY_SEMIBOLD.into()),
                ))
                .color(if selected {
                    Color32::WHITE
                } else {
                    theme::MUTED
                }),
        )
        .fill(if selected {
            theme::ACCENT_SOFT
        } else {
            theme::PANEL_2
        })
        .stroke(Stroke::new(
            1.0,
            if selected {
                theme::ACCENT
            } else {
                Color32::TRANSPARENT
            },
        ))
        .corner_radius(CornerRadius::same(5))
        .min_size(Vec2::new(54.0, 24.0)),
    )
}

pub fn separator_vertical(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(1.0, 14.0), Sense::hover());
    ui.painter().rect_filled(rect, 0, theme::LINE);
}

pub fn stat_pill(ui: &mut Ui, label: &str, value: &str, warning: bool) {
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(label)
                .font(FontId::new(11.0, FontFamily::Proportional))
                .color(theme::MUTED),
        );
        ui.label(
            egui::RichText::new(value)
                .font(FontId::new(12.0, FontFamily::Monospace))
                .color(if warning { theme::WARNING } else { theme::TEXT }),
        );
    });
    ui.add_space(6.0);
}

pub fn section_heading(ui: &mut Ui, text: &str) {
    ui.label(theme::panel_heading(text));
    ui.add_space(2.0);
}

pub fn scene_card(ui: &mut Ui, preset: LayoutPreset, active: bool) -> Response {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 42.0), Sense::click());
    let hovered = response.hovered();
    let bg = if active {
        theme::ACCENT_SOFT
    } else if hovered {
        theme::PANEL_3
    } else {
        theme::PANEL_2
    };
    let border = if active {
        theme::ACCENT
    } else if hovered {
        theme::LINE
    } else {
        Color32::TRANSPARENT
    };
    let p = ui.painter();
    p.rect(
        rect,
        CornerRadius::same(6),
        bg,
        Stroke::new(1.0, border),
        StrokeKind::Inside,
    );

    let thumb = Rect::from_min_size(rect.min + Vec2::new(8.0, 8.0), Vec2::new(46.0, 26.0));
    p.rect_filled(thumb, CornerRadius::same(3), theme::BG);
    let scale_x = thumb.width() / 1920.0;
    let scale_y = thumb.height() / 1080.0;
    for (source, r) in preset.rects(CanvasSize::HD1080) {
        let color = if source == duocast_core::HOST_SOURCE_ID {
            theme::ACCENT
        } else {
            Color32::from_rgb(0x6E, 0x8F, 0xC8)
        };
        let mini = Rect::from_min_size(
            thumb.min + Vec2::new(r.x * scale_x, r.y * scale_y),
            Vec2::new((r.w * scale_x).max(1.0), (r.h * scale_y).max(1.0)),
        );
        p.rect_filled(mini, 0, color);
    }

    p.text(
        rect.min + Vec2::new(62.0, 9.0),
        Align2::LEFT_TOP,
        preset.label(),
        FontId::new(12.0, FontFamily::Name(theme::FAMILY_SEMIBOLD.into())),
        theme::TEXT,
    );
    p.text(
        rect.min + Vec2::new(62.0, 24.0),
        Align2::LEFT_TOP,
        preset.slug(),
        FontId::new(10.0, FontFamily::Monospace),
        theme::MUTED,
    );
    if active {
        p.circle_filled(
            rect.right_center() - Vec2::new(12.0, 0.0),
            3.0,
            theme::ACCENT,
        );
    }
    response
}

pub fn source_card(
    ui: &mut Ui,
    title: &str,
    subtitle: &str,
    online: bool,
    selected: bool,
    accent: Color32,
    icon: SourceIcon,
) -> Response {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 50.0), Sense::click());
    let bg = if selected {
        theme::ACCENT_SOFT
    } else if response.hovered() {
        theme::PANEL_3
    } else {
        theme::PANEL_2
    };
    let border = if selected {
        theme::ACCENT
    } else {
        Color32::TRANSPARENT
    };
    let p = ui.painter();
    p.rect(
        rect,
        CornerRadius::same(6),
        bg,
        Stroke::new(1.0, border),
        StrokeKind::Inside,
    );

    let icon_rect = Rect::from_min_size(rect.min + Vec2::new(8.0, 9.0), Vec2::splat(30.0));
    p.rect_filled(icon_rect, CornerRadius::same(5), theme::BG);
    paint_icon(p, icon_rect.shrink(7.0), icon, accent);

    p.text(
        rect.min + Vec2::new(46.0, 9.0),
        Align2::LEFT_TOP,
        title,
        FontId::new(12.0, FontFamily::Name(theme::FAMILY_SEMIBOLD.into())),
        theme::TEXT,
    );
    p.text(
        rect.min + Vec2::new(46.0, 26.0),
        Align2::LEFT_TOP,
        subtitle,
        FontId::new(10.5, FontFamily::Proportional),
        theme::MUTED,
    );
    p.circle_filled(
        rect.right_center(),
        3.2,
        if online { theme::SUCCESS } else { theme::MUTED },
    );
    response
}

#[derive(Debug, Clone, Copy)]
pub enum SourceIcon {
    Screen,
    Laptop,
}

fn paint_icon(p: &egui::Painter, rect: Rect, icon: SourceIcon, color: Color32) {
    match icon {
        SourceIcon::Screen => {
            let screen =
                Rect::from_min_size(rect.min, Vec2::new(rect.width(), rect.height() * 0.68));
            p.rect_stroke(
                screen,
                CornerRadius::same(1),
                Stroke::new(1.4, color),
                StrokeKind::Inside,
            );
            p.line_segment(
                [
                    screen.center_bottom(),
                    screen.center_bottom() + Vec2::new(0.0, 2.5),
                ],
                Stroke::new(1.4, color),
            );
            p.line_segment(
                [
                    screen.center_bottom() + Vec2::new(-4.0, 3.0),
                    screen.center_bottom() + Vec2::new(4.0, 3.0),
                ],
                Stroke::new(1.4, color),
            );
        }
        SourceIcon::Laptop => {
            let screen =
                Rect::from_min_size(rect.min, Vec2::new(rect.width(), rect.height() * 0.60));
            p.rect_stroke(
                screen,
                CornerRadius::same(1),
                Stroke::new(1.4, color),
                StrokeKind::Inside,
            );
            let base = Rect::from_min_size(
                rect.min + Vec2::new(-1.5, rect.height() * 0.64),
                Vec2::new(rect.width() + 3.0, 2.0),
            );
            p.rect_filled(base, CornerRadius::same(1), color);
        }
    }
}

pub fn mixer_channel(
    ui: &mut Ui,
    label: &str,
    accent: Color32,
    gain_db: &mut f32,
    muted: &mut bool,
    level: f32,
) -> bool {
    let mut changed = false;
    let width = 68.0;
    egui::Frame::NONE
        .fill(theme::PANEL_2)
        .corner_radius(CornerRadius::same(6))
        .inner_margin(egui::Margin::symmetric(6, 6))
        .show(ui, |ui| {
            ui.set_width(width - 12.0);
            ui.vertical_centered(|ui| {
                ui.label(
                    egui::RichText::new(label)
                        .font(FontId::new(
                            11.0,
                            FontFamily::Name(theme::FAMILY_SEMIBOLD.into()),
                        ))
                        .color(if *muted { theme::MUTED } else { theme::TEXT }),
                );
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    changed |= fader(ui, gain_db, accent, *muted);
                    meter(ui, level, *muted);
                });
                ui.add_space(3.0);
                ui.label(
                    egui::RichText::new(if *muted {
                        "mute".to_owned()
                    } else if *gain_db <= -59.5 {
                        "-∞ dB".to_owned()
                    } else {
                        format!("{:+.0} dB", gain_db)
                    })
                    .font(FontId::new(10.0, FontFamily::Monospace))
                    .color(if *muted { theme::MUTED } else { theme::TEXT }),
                );
                let mute = ui.add(
                    egui::Button::new(
                        egui::RichText::new("M")
                            .font(FontId::new(
                                10.5,
                                FontFamily::Name(theme::FAMILY_BOLD.into()),
                            ))
                            .color(if *muted { theme::LIVE } else { theme::MUTED }),
                    )
                    .fill(if *muted {
                        theme::PANEL_3
                    } else {
                        theme::PANEL_2
                    })
                    .stroke(Stroke::new(
                        1.0,
                        if *muted { theme::LIVE } else { theme::LINE },
                    ))
                    .corner_radius(CornerRadius::same(4))
                    .min_size(Vec2::new(24.0, 18.0)),
                );
                if mute.clicked() {
                    *muted = !*muted;
                    changed = true;
                }
            });
        });
    changed
}

fn fader(ui: &mut Ui, gain_db: &mut f32, accent: Color32, muted: bool) -> bool {
    let desired = Vec2::new(18.0, 78.0);
    let (rect, response) = ui.allocate_exact_size(desired, Sense::click_and_drag());
    let mut changed = false;
    if (response.dragged() || response.clicked())
        && let Some(pos) = response.interact_pointer_pos()
    {
        let t = 1.0 - ((pos.y - rect.top()) / rect.height()).clamp(0.0, 1.0);
        let new_value = -60.0 + t * 72.0;
        if (new_value - *gain_db).abs() > 0.05 {
            *gain_db = new_value.clamp(-60.0, 12.0);
            changed = true;
        }
    }
    let t = ((*gain_db + 60.0) / 72.0).clamp(0.0, 1.0);
    let p = ui.painter();
    let rail = Rect::from_center_size(rect.center(), Vec2::new(4.0, rect.height() - 4.0));
    p.rect_filled(rail, CornerRadius::same(2), theme::BG);
    let fill_top = rail.bottom() - rail.height() * t;
    let fill = Rect::from_min_max(
        egui::pos2(rail.left(), fill_top),
        egui::pos2(rail.right(), rail.bottom()),
    );
    p.rect_filled(
        fill,
        CornerRadius::same(2),
        if muted { theme::MUTED } else { accent },
    );
    let handle =
        Rect::from_center_size(egui::pos2(rect.center().x, fill_top), Vec2::new(14.0, 6.0));
    p.rect_filled(handle, CornerRadius::same(2), theme::TEXT);
    if response.hovered() || response.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
    }
    changed
}

fn meter(ui: &mut Ui, level: f32, muted: bool) {
    let desired = Vec2::new(7.0, 78.0);
    let (rect, _) = ui.allocate_exact_size(desired, Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(2), theme::BG);
    let segments = 18;
    let gap = 1.5;
    let seg_h = (rect.height() - gap * (segments as f32 - 1.0)) / segments as f32;
    let lit = (level.clamp(0.0, 1.0) * segments as f32).round() as usize;
    for index in 0..segments {
        let y = rect.bottom() - (index as f32 + 1.0) * seg_h - index as f32 * gap;
        let color = if muted {
            theme::PANEL_3
        } else if index >= segments - 3 {
            theme::LIVE
        } else if index >= segments - 6 {
            theme::WARNING
        } else {
            theme::SUCCESS
        };
        let color = if index < lit { color } else { theme::PANEL_3 };
        p.rect_filled(
            Rect::from_min_size(egui::pos2(rect.left(), y), Vec2::new(rect.width(), seg_h)),
            1,
            color,
        );
    }
}

pub fn dashed_rect(p: &egui::Painter, rect: Rect, color: Color32, dash: f32, gap: f32) {
    dashed_line(p, rect.left_top(), rect.right_top(), color, dash, gap);
    dashed_line(p, rect.right_top(), rect.right_bottom(), color, dash, gap);
    dashed_line(p, rect.right_bottom(), rect.left_bottom(), color, dash, gap);
    dashed_line(p, rect.left_bottom(), rect.left_top(), color, dash, gap);
}

fn dashed_line(
    p: &egui::Painter,
    start: egui::Pos2,
    end: egui::Pos2,
    color: Color32,
    dash: f32,
    gap: f32,
) {
    let total = start.distance(end);
    if total <= 0.0 {
        return;
    }
    let dir = (end - start) / total;
    let mut distance = 0.0;
    while distance < total {
        let segment_end = (distance + dash).min(total);
        p.line_segment(
            [start + dir * distance, start + dir * segment_end],
            Stroke::new(1.0, color),
        );
        distance += dash + gap;
    }
}

pub fn empty_state(ui: &mut Ui, title: &str, body: &str) {
    ui.add_space(8.0);
    ui.label(
        egui::RichText::new(title)
            .font(FontId::new(
                12.0,
                FontFamily::Name(theme::FAMILY_SEMIBOLD.into()),
            ))
            .color(theme::TEXT),
    );
    ui.label(theme::muted(body));
}
