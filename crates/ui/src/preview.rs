//! Program canvas and source painters.
//!
//! This is the Phase 1 compositor preview: a deterministic vector test pattern for
//! the host and a clearly-labelled placeholder for the remote source. The same
//! scene coordinates will feed the wgpu render graph in Phase 3.

use egui::{
    Color32, CornerRadius, FontFamily, FontId, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, Vec2,
};

use duocast_core::layout::{CanvasSize, Size, fit_rect};
use duocast_core::scene::{AGENT_SOURCE_ID, HOST_SOURCE_ID, Scene};

use crate::theme;
use crate::widgets::dashed_rect;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DragMode {
    Move,
    Resize,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct DragState {
    index: usize,
    mode: DragMode,
    start_pointer: duocast_core::layout::Point,
    start_rect: duocast_core::layout::Rect,
}

#[derive(Default)]
pub(crate) struct CanvasState {
    pub selected: Option<usize>,
    pub drag: Option<DragState>,
    pub safe_area: bool,
    hover_source: Option<usize>,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct CanvasOutcome {
    pub commit: bool,
}

pub struct CanvasSources<'a> {
    pub live: bool,
    pub agent_live: bool,
    pub capture: Option<(&'a egui::TextureHandle, Size)>,
    pub program_texture: Option<egui::TextureId>,
}

pub fn program_canvas(
    ui: &mut Ui,
    scene: &mut Scene,
    state: &mut CanvasState,
    time: f64,
    fps: f32,
    sources: CanvasSources<'_>,
) -> CanvasOutcome {
    let CanvasSources {
        live,
        agent_live,
        capture,
        program_texture,
    } = sources;
    let avail = ui.available_size();
    let max_w = avail.x.max(320.0);
    let max_h = (avail.y - 4.0).max(200.0);
    let width = max_w.min(max_h * 16.0 / 9.0);
    let height = width * 9.0 / 16.0;
    let offset = ((ui.available_width() - width) / 2.0).max(0.0);

    let mut outcome = CanvasOutcome::default();
    ui.horizontal(|ui| {
        ui.add_space(offset);
        let (rect, response) =
            ui.allocate_exact_size(Vec2::new(width, height), Sense::click_and_drag());
        let p = ui.painter();
        p.rect_filled(rect.expand(1.0), CornerRadius::same(3), theme::LINE);
        p.rect_filled(rect, CornerRadius::same(2), Color32::BLACK);

        let canvas_rect = rect;
        let scale = canvas_rect.width() / scene.canvas.width.max(1) as f32;

        if let Some(texture_id) = program_texture {
            p.image(
                texture_id,
                canvas_rect,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
        }

        // Source items, in z-order. When the wgpu program texture is available
        // the sources are already composited; only editor overlays remain here.
        for (index, item) in scene.items.iter().enumerate() {
            let item_rect = map_rect(canvas_rect, scene.canvas, item.rect());
            if program_texture.is_none() {
                let source_size = if item.source_id == HOST_SOURCE_ID {
                    capture
                        .map(|(_, size)| size)
                        .unwrap_or(Size::new(16.0, 9.0))
                } else {
                    Size::new(16.0, 9.0)
                };
                let fit = fit_rect(source_size, item.rect(), item.fit, item.crop);
                let fitted = map_rect(canvas_rect, scene.canvas, fit.rect);
                let clipped = fitted.intersect(item_rect).intersect(canvas_rect);
                if clipped.width() <= 1.0 || clipped.height() <= 1.0 {
                    continue;
                }
                let painter = p.with_clip_rect(clipped);
                if item.source_id == HOST_SOURCE_ID {
                    if let Some((texture, _)) = capture {
                        painter.image(
                            texture.id(),
                            clipped,
                            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                            Color32::WHITE,
                        );
                    } else {
                        paint_test_pattern(&painter, clipped, time, true);
                    }
                } else if item.source_id == AGENT_SOURCE_ID {
                    paint_agent_placeholder(&painter, clipped);
                } else {
                    painter.rect_filled(clipped, 0, theme::PANEL_2);
                }
            }

            if state.selected == Some(index) {
                p.rect_stroke(
                    item_rect,
                    CornerRadius::same(2),
                    Stroke::new(2.0, theme::ACCENT),
                    StrokeKind::Inside,
                );
                for corner in [
                    item_rect.left_top(),
                    item_rect.right_top(),
                    item_rect.left_bottom(),
                    item_rect.right_bottom(),
                ] {
                    p.rect_filled(
                        Rect::from_center_size(corner, Vec2::splat(7.0)),
                        CornerRadius::same(1),
                        theme::ACCENT,
                    );
                }
                let handle = Rect::from_center_size(item_rect.right_bottom(), Vec2::splat(13.0));
                p.rect_filled(handle, CornerRadius::same(2), theme::TEXT);
                p.rect_stroke(
                    handle,
                    CornerRadius::same(2),
                    Stroke::new(1.0, theme::ACCENT),
                    StrokeKind::Inside,
                );
            }

            // Small source label, drawn last so it sits above the video.
            let label = if item.source_id == HOST_SOURCE_ID {
                if live {
                    "HOST · LIVE CAPTURE"
                } else {
                    "HOST · TEST PATTERN"
                }
            } else if agent_live {
                "LAPTOP · LIVE"
            } else {
                "LAPTOP · OFFLINE"
            };
            let label_font = FontId::new(
                (11.0 * scale.clamp(0.7, 1.4)).clamp(8.0, 13.0),
                FontFamily::Name(theme::FAMILY_SEMIBOLD.into()),
            );
            let galley = p.layout_no_wrap(label.to_owned(), label_font, theme::TEXT);
            let pad = Vec2::new(6.0, 3.0);
            let tag_rect = Rect::from_min_size(
                item_rect.min + Vec2::new(8.0, 8.0),
                galley.size() + pad * 2.0,
            );
            if tag_rect.width() < item_rect.width() - 12.0 {
                p.rect_filled(
                    tag_rect,
                    CornerRadius::same(3),
                    Color32::from_black_alpha(170),
                );
                p.galley(tag_rect.min + pad, galley, theme::TEXT);
            }
        }

        if state.safe_area {
            let safe = Rect::from_min_max(
                canvas_rect.min + canvas_rect.size() * 0.05,
                canvas_rect.max - canvas_rect.size() * 0.05,
            );
            dashed_rect(p, safe, Color32::from_white_alpha(55), 6.0, 5.0);
        }

        p.text(
            canvas_rect.left_bottom() + Vec2::new(8.0, -8.0),
            egui::Align2::LEFT_BOTTOM,
            format!(
                "{}×{} · {:.0} fps preview · fit",
                scene.canvas.width,
                scene.canvas.height,
                fps.clamp(0.0, 240.0)
            ),
            FontId::new(9.5, FontFamily::Monospace),
            Color32::from_white_alpha(90),
        );

        // Interaction.
        let pointer = response
            .interact_pointer_pos()
            .or_else(|| response.hover_pos());
        if let Some(pos) = pointer
            && canvas_rect.contains(pos)
        {
            let canvas_pos = to_canvas(pos, canvas_rect, scene.canvas);
            if let Some(index) = scene.hit_test(canvas_pos) {
                state.hover_source = Some(index);
                let item_rect = map_rect(canvas_rect, scene.canvas, scene.items[index].rect());
                let near_handle = (pos - item_rect.right_bottom()).length() < 16.0;
                if near_handle {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeNwSe);
                } else {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
                }
            } else {
                state.hover_source = None;
            }
        }

        if response.drag_started()
            && let Some(pos) = response.interact_pointer_pos()
            && canvas_rect.contains(pos)
        {
            let canvas_pos = to_canvas(pos, canvas_rect, scene.canvas);
            if let Some(index) = scene.hit_test(canvas_pos) {
                state.selected = Some(index);
                let item_rect = map_rect(canvas_rect, scene.canvas, scene.items[index].rect());
                let mode = if (pos - item_rect.right_bottom()).length() < 16.0 {
                    DragMode::Resize
                } else {
                    DragMode::Move
                };
                state.drag = Some(DragState {
                    index,
                    mode,
                    start_pointer: canvas_pos,
                    start_rect: scene.items[index].rect(),
                });
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            } else {
                state.selected = None;
            }
        }

        if response.dragged()
            && let Some(drag) = state.drag
            && let Some(pos) = response.interact_pointer_pos()
        {
            let current = to_canvas(pos, canvas_rect, scene.canvas);
            let dx = current.x - drag.start_pointer.x;
            let dy = current.y - drag.start_pointer.y;
            if let Some(item) = scene.items.get_mut(drag.index) {
                match drag.mode {
                    DragMode::Move => {
                        item.set_rect(
                            duocast_core::layout::Rect::new(
                                drag.start_rect.x + dx,
                                drag.start_rect.y + dy,
                                drag.start_rect.w,
                                drag.start_rect.h,
                            ),
                            true,
                        );
                        item.clamp_to(scene.canvas);
                    }
                    DragMode::Resize => {
                        item.resize_to(
                            drag.start_rect.w + dx,
                            drag.start_rect.h + dy,
                            scene.canvas,
                            true,
                        );
                    }
                }
            }
        }

        if response.drag_stopped() {
            state.drag = None;
            outcome.commit = true;
        }

        if response.clicked()
            && let Some(pos) = response.interact_pointer_pos()
        {
            let canvas_pos = to_canvas(pos, canvas_rect, scene.canvas);
            state.selected = scene.hit_test(canvas_pos);
        }

        if response.hovered()
            && let Some(index) = state.hover_source
        {
            let source = &scene.items[index].source_id;
            let label = if source == HOST_SOURCE_ID {
                "Host screen · test pattern"
            } else {
                "Laptop · menunggu koneksi"
            };
            response.clone().on_hover_text(label);
        }
    });

    outcome
}

pub fn paint_test_pattern(p: &egui::Painter, rect: Rect, time: f64, show_timecode: bool) {
    if rect.width() < 2.0 || rect.height() < 2.0 {
        return;
    }
    let seconds = time as f32;
    let bars_bottom = rect.top() + rect.height() * 0.60;
    let bar_w = rect.width() / 7.0;
    let colors = [
        Color32::from_rgb(235, 235, 235),
        Color32::from_rgb(235, 235, 16),
        Color32::from_rgb(16, 235, 235),
        Color32::from_rgb(16, 235, 16),
        Color32::from_rgb(235, 16, 235),
        Color32::from_rgb(235, 16, 16),
        Color32::from_rgb(16, 16, 235),
    ];
    for (index, color) in colors.iter().enumerate() {
        let bar = Rect::from_min_max(
            Pos2::new(rect.left() + index as f32 * bar_w, rect.top()),
            Pos2::new(rect.left() + (index + 1) as f32 * bar_w + 0.5, bars_bottom),
        );
        p.rect_filled(bar, 0, *color);
    }

    let tiny = rect.height() < 110.0;
    let compact = rect.height() < 260.0;
    let strip_bottom = rect.top() + rect.height() * if compact { 0.76 } else { 0.735 };
    p.rect_filled(
        Rect::from_min_max(
            Pos2::new(rect.left(), bars_bottom),
            Pos2::new(rect.right(), strip_bottom),
        ),
        0,
        theme::DARK_PATTERN,
    );
    if !tiny {
        let title_size = (rect.height() * if compact { 0.042 } else { 0.034 }).clamp(7.0, 18.0);
        p.text(
            Pos2::new(
                rect.left() + rect.width() * 0.03,
                bars_bottom + rect.height() * 0.018,
            ),
            egui::Align2::LEFT_TOP,
            "DUOCAST TEST PATTERN",
            FontId::new(title_size, FontFamily::Name(theme::FAMILY_BOLD.into())),
            theme::TEXT,
        );
        if !compact {
            p.text(
                Pos2::new(
                    rect.left() + rect.width() * 0.03,
                    bars_bottom + rect.height() * 0.080,
                ),
                egui::Align2::LEFT_TOP,
                "HOST SOURCE · 1920×1080 · 60 FPS",
                FontId::new((title_size * 0.58).max(6.5), FontFamily::Monospace),
                theme::MUTED,
            );
        }
    }

    let ramp_top = strip_bottom;
    let ramp_bottom = rect.top() + rect.height() * if compact { 0.86 } else { 0.84 };
    let steps = 16;
    let step_w = rect.width() / steps as f32;
    for step in 0..steps {
        let level = (step * 255 / (steps - 1)) as u8;
        let bar = Rect::from_min_max(
            Pos2::new(rect.left() + step as f32 * step_w, ramp_top),
            Pos2::new(rect.left() + (step + 1) as f32 * step_w + 0.5, ramp_bottom),
        );
        p.rect_filled(bar, 0, Color32::from_gray(level));
    }

    // A/V sync flash.
    if (seconds.fract()) < 0.1 {
        p.rect_filled(
            Rect::from_min_size(rect.min, Vec2::splat((rect.height() * 0.05).max(5.0))),
            0,
            theme::LIVE,
        );
    }

    // Moving box.
    let box_w = (rect.width() * 0.12).max(16.0);
    let box_h = (rect.height() * 0.09).max(10.0);
    let travel = (rect.width() - box_w - rect.width() * 0.06).max(1.0);
    let phase = (seconds / 5.0).fract();
    let triangle = if phase < 0.5 {
        phase * 2.0
    } else {
        (1.0 - phase) * 2.0
    };
    let box_x = rect.left() + rect.width() * 0.03 + triangle * travel;
    let box_y = rect.top() + rect.height() * 0.88;
    let outer = Rect::from_min_size(Pos2::new(box_x, box_y), Vec2::new(box_w, box_h));
    p.rect_filled(outer, 0, Color32::BLACK);
    p.rect_filled(outer.shrink(2.0), 0, Color32::WHITE);
    p.rect_filled(
        Rect::from_center_size(outer.center(), Vec2::new(3.0, (box_h - 6.0).max(1.0))),
        0,
        theme::LIVE,
    );

    if show_timecode && rect.width() > 520.0 {
        let whole = seconds as u64;
        let millis = (seconds.fract() * 1000.0) as u32;
        let timecode = format!(
            "T+{:02}:{:02}:{:02}.{:03}",
            whole / 3600,
            (whole % 3600) / 60,
            whole % 60,
            millis
        );
        let size = (rect.height() * 0.025).clamp(7.0, 13.0);
        p.text(
            rect.right_bottom() - Vec2::new(8.0, 8.0),
            egui::Align2::RIGHT_BOTTOM,
            timecode,
            FontId::new(size, FontFamily::Monospace),
            theme::ACCENT,
        );
        p.text(
            rect.left_bottom() - Vec2::new(-8.0, 8.0),
            egui::Align2::LEFT_BOTTOM,
            format!("FRAME {:06}", (seconds * 60.0) as u64),
            FontId::new(size, FontFamily::Monospace),
            theme::MUTED,
        );
    }
}

pub fn paint_agent_placeholder(p: &egui::Painter, rect: Rect) {
    p.rect_filled(rect, 0, Color32::from_rgb(0x11, 0x16, 0x21));
    // Faint diagonal hatch to make "no source" obvious without text colour alone.
    let step = 22.0;
    let mut x = rect.left() - rect.height();
    while x < rect.right() {
        p.line_segment(
            [
                Pos2::new(x, rect.bottom()),
                Pos2::new(x + rect.height(), rect.top()),
            ],
            Stroke::new(1.0, Color32::from_white_alpha(7)),
        );
        x += step;
    }
    let inset = rect.shrink(10.0);
    if inset.width() > 20.0 && inset.height() > 20.0 {
        dashed_rect(p, inset, Color32::from_white_alpha(45), 6.0, 5.0);
    }

    let icon_w = (rect.width() * 0.15).clamp(24.0, 80.0);
    let icon_rect = Rect::from_center_size(
        rect.center() - Vec2::new(0.0, rect.height() * 0.10),
        Vec2::new(icon_w, icon_w * 0.62),
    );
    p.rect_stroke(
        icon_rect,
        CornerRadius::same(3),
        Stroke::new(2.0, theme::MUTED),
        StrokeKind::Inside,
    );
    p.rect_filled(
        Rect::from_min_size(
            icon_rect.left_bottom() + Vec2::new(-icon_w * 0.12, 3.0),
            Vec2::new(icon_w * 1.24, 3.0),
        ),
        CornerRadius::same(1),
        theme::MUTED,
    );

    let title_size = (rect.height() * 0.030).clamp(10.0, 18.0);
    p.text(
        rect.center() + Vec2::new(0.0, icon_w * 0.55),
        egui::Align2::CENTER_CENTER,
        "Menunggu laptop",
        FontId::new(title_size, FontFamily::Name(theme::FAMILY_SEMIBOLD.into())),
        theme::TEXT,
    );
    p.text(
        rect.center() + Vec2::new(0.0, icon_w * 0.55 + title_size + 6.0),
        egui::Align2::CENTER_CENTER,
        "Jalankan mode Agent untuk mengirim layar",
        FontId::new((title_size * 0.62).max(7.0), FontFamily::Proportional),
        theme::MUTED,
    );
}

fn map_rect(canvas_screen: Rect, canvas: CanvasSize, source: duocast_core::layout::Rect) -> Rect {
    let sx = canvas_screen.width() / canvas.width.max(1) as f32;
    let sy = canvas_screen.height() / canvas.height.max(1) as f32;
    Rect::from_min_size(
        Pos2::new(
            canvas_screen.left() + source.x * sx,
            canvas_screen.top() + source.y * sy,
        ),
        Vec2::new(source.w * sx, source.h * sy),
    )
}

fn to_canvas(pos: Pos2, canvas_screen: Rect, canvas: CanvasSize) -> duocast_core::layout::Point {
    duocast_core::layout::Point::new(
        ((pos.x - canvas_screen.left()) / canvas_screen.width() * canvas.width as f32)
            .clamp(0.0, canvas.width as f32),
        ((pos.y - canvas_screen.top()) / canvas_screen.height() * canvas.height as f32)
            .clamp(0.0, canvas.height as f32),
    )
}

/// Draw a source preview as its own card, used by the Agent share screen and the
/// Preview dialog.
pub fn source_preview(
    ui: &mut Ui,
    aspect: f32,
    time: f64,
    remote: bool,
    capture: Option<egui::TextureId>,
) -> Rect {
    let width = ui.available_width();
    let height = width / aspect.max(0.1);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(6), Color32::BLACK);
    if let Some(texture) = capture {
        p.image(
            texture,
            rect.shrink(1.0),
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            Color32::WHITE,
        );
    } else if remote {
        paint_agent_placeholder(p, rect.shrink(1.0));
    } else {
        paint_test_pattern(p, rect.shrink(1.0), time, true);
    }
    p.rect_stroke(
        rect,
        CornerRadius::same(6),
        Stroke::new(1.0, theme::LINE),
        StrokeKind::Inside,
    );
    rect
}
