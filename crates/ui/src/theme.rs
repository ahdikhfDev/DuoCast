//! Shared visual language for DuoCast.
//!
//! The tokens mirror `02-UI-UX-SYSTEM.md`. The studio is dark, dense and calm;
//! colour is reserved for status. Both Inter and JetBrains Mono are bundled, so the
//! app never fetches fonts at runtime.

use std::sync::Arc;

use egui::{
    Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Stroke, Style,
    TextStyle, Visuals,
};

pub const BG: Color32 = Color32::from_rgb(0x0B, 0x0E, 0x14);
pub const PANEL: Color32 = Color32::from_rgb(0x12, 0x17, 0x22);
pub const PANEL_2: Color32 = Color32::from_rgb(0x17, 0x1D, 0x2A);
pub const PANEL_3: Color32 = Color32::from_rgb(0x1E, 0x26, 0x35);
pub const LINE: Color32 = Color32::from_rgb(0x26, 0x30, 0x41);
pub const TEXT: Color32 = Color32::from_rgb(0xE6, 0xEA, 0xF2);
pub const MUTED: Color32 = Color32::from_rgb(0x8C, 0x97, 0xA8);
pub const ACCENT: Color32 = Color32::from_rgb(0x4F, 0x8C, 0xFF);
pub const ACCENT_SOFT: Color32 = Color32::from_rgb(0x1C, 0x2C, 0x4A);
pub const LIVE: Color32 = Color32::from_rgb(0xFF, 0x4D, 0x4F);
pub const SUCCESS: Color32 = Color32::from_rgb(0x2F, 0xBF, 0x71);
pub const WARNING: Color32 = Color32::from_rgb(0xF5, 0xA6, 0x23);
pub const DANGER: Color32 = Color32::from_rgb(0xE5, 0x48, 0x4D);
pub const DARK_PATTERN: Color32 = Color32::from_rgb(0x12, 0x17, 0x22);

pub const RADIUS_SM: u8 = 6;
pub const RADIUS_MD: u8 = 10;
pub const RADIUS_LG: u8 = 14;

pub const FONT_INTER: &str = "inter";
pub const FONT_INTER_MEDIUM: &str = "inter-medium";
pub const FONT_INTER_SEMIBOLD: &str = "inter-semibold";
pub const FONT_INTER_BOLD: &str = "inter-bold";
pub const FONT_MONO: &str = "jbmono";
pub const FONT_MONO_BOLD: &str = "jbmono-bold";

pub const FAMILY_MEDIUM: &str = "Inter Medium";
pub const FAMILY_SEMIBOLD: &str = "Inter SemiBold";
pub const FAMILY_BOLD: &str = "Inter Bold";
pub const FAMILY_MONO_BOLD: &str = "JetBrains Mono Bold";

pub fn install(ctx: &egui::Context, ui_scale: f32) {
    install_fonts(ctx);
    ctx.set_theme(egui::ThemePreference::Dark);
    let style = build_style();
    ctx.all_styles_mut(move |slot| *slot = style.clone());
    ctx.set_zoom_factor(ui_scale.clamp(0.9, 1.3));
}

fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();

    fonts.font_data.insert(
        FONT_INTER.to_owned(),
        Arc::new(FontData::from_static(include_bytes!(
            "../../../assets/fonts/Inter-Regular.ttf"
        ))),
    );
    fonts.font_data.insert(
        FONT_INTER_MEDIUM.to_owned(),
        Arc::new(FontData::from_static(include_bytes!(
            "../../../assets/fonts/Inter-Medium.ttf"
        ))),
    );
    fonts.font_data.insert(
        FONT_INTER_SEMIBOLD.to_owned(),
        Arc::new(FontData::from_static(include_bytes!(
            "../../../assets/fonts/Inter-SemiBold.ttf"
        ))),
    );
    fonts.font_data.insert(
        FONT_INTER_BOLD.to_owned(),
        Arc::new(FontData::from_static(include_bytes!(
            "../../../assets/fonts/Inter-Bold.ttf"
        ))),
    );
    fonts.font_data.insert(
        FONT_MONO.to_owned(),
        Arc::new(FontData::from_static(include_bytes!(
            "../../../assets/fonts/JetBrainsMono-Regular.ttf"
        ))),
    );
    fonts.font_data.insert(
        FONT_MONO_BOLD.to_owned(),
        Arc::new(FontData::from_static(include_bytes!(
            "../../../assets/fonts/JetBrainsMono-Bold.ttf"
        ))),
    );

    let proportional = fonts
        .families
        .get_mut(&FontFamily::Proportional)
        .expect("default proportional family");
    proportional.insert(0, FONT_INTER.to_owned());

    let monospace = fonts
        .families
        .get_mut(&FontFamily::Monospace)
        .expect("default monospace family");
    monospace.insert(0, FONT_MONO.to_owned());

    fonts.families.insert(
        FontFamily::Name(FAMILY_MEDIUM.into()),
        vec![FONT_INTER_MEDIUM.to_owned(), FONT_INTER.to_owned()],
    );
    fonts.families.insert(
        FontFamily::Name(FAMILY_SEMIBOLD.into()),
        vec![FONT_INTER_SEMIBOLD.to_owned(), FONT_INTER.to_owned()],
    );
    fonts.families.insert(
        FontFamily::Name(FAMILY_BOLD.into()),
        vec![FONT_INTER_BOLD.to_owned(), FONT_INTER.to_owned()],
    );
    fonts.families.insert(
        FontFamily::Name(FAMILY_MONO_BOLD.into()),
        vec![FONT_MONO_BOLD.to_owned(), FONT_MONO.to_owned()],
    );

    ctx.set_fonts(fonts);
}

fn build_style() -> Style {
    let mut style = Style::default();
    style.spacing.item_spacing = egui::vec2(8.0, 8.0);
    style.spacing.button_padding = egui::vec2(10.0, 6.0);
    style.spacing.interact_size = egui::vec2(32.0, 30.0);
    style.spacing.window_margin = Margin::same(14);
    style.spacing.menu_margin = Margin::same(8);
    style.spacing.indent = 18.0;
    style.spacing.slider_width = 150.0;
    style.animation_time = 0.14;

    style.text_styles.insert(
        TextStyle::Heading,
        FontId::new(20.0, FontFamily::Name(FAMILY_SEMIBOLD.into())),
    );
    style
        .text_styles
        .insert(TextStyle::Body, FontId::new(13.0, FontFamily::Proportional));
    style.text_styles.insert(
        TextStyle::Button,
        FontId::new(13.0, FontFamily::Name(FAMILY_MEDIUM.into())),
    );
    style.text_styles.insert(
        TextStyle::Small,
        FontId::new(11.5, FontFamily::Proportional),
    );
    style.text_styles.insert(
        TextStyle::Monospace,
        FontId::new(12.0, FontFamily::Monospace),
    );
    style.text_styles.insert(
        TextStyle::Name("PanelHeading".into()),
        FontId::new(11.0, FontFamily::Name(FAMILY_SEMIBOLD.into())),
    );
    style.text_styles.insert(
        TextStyle::Name("Stat".into()),
        FontId::new(12.0, FontFamily::Monospace),
    );
    style.text_styles.insert(
        TextStyle::Name("CodeLarge".into()),
        FontId::new(32.0, FontFamily::Name(FAMILY_MONO_BOLD.into())),
    );

    let mut visuals = Visuals::dark();
    visuals.override_text_color = Some(TEXT);
    visuals.panel_fill = bg();
    visuals.window_fill = PANEL;
    visuals.extreme_bg_color = BG;
    visuals.faint_bg_color = PANEL_2;
    visuals.window_stroke = Stroke::new(1.0, LINE);
    visuals.window_corner_radius = CornerRadius::same(RADIUS_LG);
    visuals.menu_corner_radius = CornerRadius::same(RADIUS_MD);
    visuals.window_shadow = egui::epaint::Shadow {
        offset: [0, 8],
        blur: 24,
        spread: 0,
        color: Color32::from_black_alpha(120),
    };
    visuals.popup_shadow = egui::epaint::Shadow {
        offset: [0, 4],
        blur: 16,
        spread: 0,
        color: Color32::from_black_alpha(100),
    };
    visuals.warn_fg_color = WARNING;
    visuals.error_fg_color = DANGER;
    visuals.hyperlink_color = ACCENT;
    visuals.selection.bg_fill = ACCENT_SOFT;
    visuals.selection.stroke = Stroke::new(1.0, ACCENT);
    visuals.slider_trailing_fill = true;
    visuals.button_frame = true;

    visuals.widgets.noninteractive.bg_fill = PANEL;
    visuals.widgets.noninteractive.weak_bg_fill = PANEL;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, LINE);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(RADIUS_SM);

    visuals.widgets.inactive.bg_fill = PANEL_2;
    visuals.widgets.inactive.weak_bg_fill = PANEL_2;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, LINE);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(RADIUS_SM);

    visuals.widgets.hovered.bg_fill = PANEL_3;
    visuals.widgets.hovered.weak_bg_fill = PANEL_3;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, ACCENT);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, TEXT);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(RADIUS_SM);

    visuals.widgets.active.bg_fill = ACCENT_SOFT;
    visuals.widgets.active.weak_bg_fill = ACCENT_SOFT;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0, ACCENT);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0, TEXT);
    visuals.widgets.active.corner_radius = CornerRadius::same(RADIUS_SM);

    visuals.widgets.open.bg_fill = ACCENT_SOFT;
    visuals.widgets.open.weak_bg_fill = ACCENT_SOFT;
    visuals.widgets.open.bg_stroke = Stroke::new(1.0, ACCENT);
    visuals.widgets.open.fg_stroke = Stroke::new(1.0, TEXT);
    visuals.widgets.open.corner_radius = CornerRadius::same(RADIUS_SM);

    style.visuals = visuals;
    style
}

pub fn bg() -> Color32 {
    BG
}

pub fn title(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text)
        .font(FontId::new(20.0, FontFamily::Name(FAMILY_SEMIBOLD.into())))
        .color(TEXT)
}

pub fn heading(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text)
        .font(FontId::new(13.0, FontFamily::Name(FAMILY_SEMIBOLD.into())))
        .color(TEXT)
}

pub fn panel_heading(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text.into().to_uppercase())
        .font(FontId::new(11.0, FontFamily::Name(FAMILY_SEMIBOLD.into())))
        .color(MUTED)
}

pub fn body(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text).font(FontId::new(13.0, FontFamily::Proportional))
}

pub fn small(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text).font(FontId::new(11.5, FontFamily::Proportional))
}

pub fn muted(text: impl Into<String>) -> egui::RichText {
    small(text).color(MUTED)
}

pub fn mono(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text).font(FontId::new(12.0, FontFamily::Monospace))
}

pub fn accent_button(text: impl Into<String>) -> egui::Button<'static> {
    egui::Button::new(
        egui::RichText::new(text.into())
            .font(FontId::new(13.0, FontFamily::Name(FAMILY_SEMIBOLD.into())))
            .color(Color32::WHITE),
    )
    .fill(ACCENT)
    .stroke(Stroke::new(1.0, ACCENT))
    .corner_radius(CornerRadius::same(RADIUS_SM))
}

pub fn live_button(text: impl Into<String>) -> egui::Button<'static> {
    egui::Button::new(
        egui::RichText::new(text.into())
            .font(FontId::new(13.0, FontFamily::Name(FAMILY_SEMIBOLD.into())))
            .color(Color32::WHITE),
    )
    .fill(LIVE)
    .stroke(Stroke::new(1.0, LIVE))
    .corner_radius(CornerRadius::same(RADIUS_SM))
}

pub fn ghost_button(text: impl Into<String>) -> egui::Button<'static> {
    egui::Button::new(
        egui::RichText::new(text.into())
            .font(FontId::new(13.0, FontFamily::Name(FAMILY_MEDIUM.into())))
            .color(TEXT),
    )
    .fill(PANEL_2)
    .stroke(Stroke::new(1.0, LINE))
    .corner_radius(CornerRadius::same(RADIUS_SM))
}

pub fn status_dot(ui: &mut egui::Ui, color: Color32, size: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
    ui.painter().circle_filled(rect.center(), size / 2.0, color);
}

pub fn chip(ui: &mut egui::Ui, text: &str, fg: Color32, bg: Color32) {
    egui::Frame::NONE
        .fill(bg)
        .corner_radius(CornerRadius::same(4))
        .inner_margin(Margin::symmetric(6, 2))
        .show(ui, |ui| {
            ui.label(
                egui::RichText::new(text)
                    .font(FontId::new(10.5, FontFamily::Name(FAMILY_SEMIBOLD.into())))
                    .color(fg),
            );
        });
}
