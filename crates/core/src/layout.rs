//! Canvas geometry, fit/crop maths and the five MVP layout presets.
//!
//! All coordinates are canvas pixels. The editor snaps to an 8 px grid, while
//! stored scenes keep integer pixels so a layout round-trips exactly between
//! sessions.

use serde::{Deserialize, Serialize};

use crate::scene::{AGENT_SOURCE_ID, HOST_SOURCE_ID};

pub const SNAP_GRID: f32 = 8.0;
pub const PRESET_GAP: f32 = 8.0;
pub const PRESET_MARGIN: f32 = 32.0;

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Size {
    pub width: f32,
    pub height: f32,
}

impl Point {
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
}

impl Size {
    pub const fn new(width: f32, height: f32) -> Self {
        Self { width, height }
    }

    pub fn aspect(self) -> f32 {
        if self.height <= f32::EPSILON {
            16.0 / 9.0
        } else {
            self.width / self.height
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn from_size(size: Size) -> Self {
        Self::new(0.0, 0.0, size.width, size.height)
    }

    pub fn right(self) -> f32 {
        self.x + self.w
    }

    pub fn bottom(self) -> f32 {
        self.y + self.h
    }

    pub fn size(self) -> Size {
        Size::new(self.w, self.h)
    }

    pub fn center(self) -> Point {
        Point::new(self.x + self.w / 2.0, self.y + self.h / 2.0)
    }

    pub fn contains(self, point: Point) -> bool {
        point.x >= self.x && point.y >= self.y && point.x < self.right() && point.y < self.bottom()
    }

    pub fn is_inside(self, outer: Rect) -> bool {
        self.x >= outer.x - 0.01
            && self.y >= outer.y - 0.01
            && self.right() <= outer.right() + 0.01
            && self.bottom() <= outer.bottom() + 0.01
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanvasSize {
    pub width: u32,
    pub height: u32,
}

impl CanvasSize {
    pub const HD1080: Self = Self {
        width: 1920,
        height: 1080,
    };
    pub const HD720: Self = Self {
        width: 1280,
        height: 720,
    };

    pub const fn new(width: u32, height: u32) -> Self {
        Self { width, height }
    }

    pub fn size(self) -> Size {
        Size::new(self.width as f32, self.height as f32)
    }

    pub fn rect(self) -> Rect {
        Rect::from_size(self.size())
    }

    pub fn aspect(self) -> f32 {
        self.size().aspect()
    }
}

impl Default for CanvasSize {
    fn default() -> Self {
        Self::HD1080
    }
}

/// Fractional crop applied before scaling. Values are clamped to 0..1 and the
/// crop is prevented from consuming the whole source.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Crop {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl Default for Crop {
    fn default() -> Self {
        Self {
            left: 0.0,
            top: 0.0,
            right: 0.0,
            bottom: 0.0,
        }
    }
}

impl Crop {
    pub fn is_zero(self) -> bool {
        self.left == 0.0 && self.top == 0.0 && self.right == 0.0 && self.bottom == 0.0
    }

    pub fn sanitized(self) -> Self {
        let mut crop = Self {
            left: self.left.clamp(0.0, 0.95),
            top: self.top.clamp(0.0, 0.95),
            right: self.right.clamp(0.0, 0.95),
            bottom: self.bottom.clamp(0.0, 0.95),
        };
        if crop.left + crop.right >= 0.99 {
            crop.left = 0.0;
            crop.right = 0.0;
        }
        if crop.top + crop.bottom >= 0.99 {
            crop.top = 0.0;
            crop.bottom = 0.0;
        }
        crop
    }

    /// UV rectangle in 0..1 space.
    pub fn uv(self) -> Rect {
        let c = self.sanitized();
        Rect::new(
            c.left,
            c.top,
            (1.0 - c.left - c.right).max(0.001),
            (1.0 - c.top - c.bottom).max(0.001),
        )
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Fit {
    #[default]
    Contain,
    Cover,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FitOutput {
    /// Rectangle to draw. For `Cover`, this may extend outside the destination;
    /// callers clip to the destination rect.
    pub rect: Rect,
    /// Source UV rectangle to sample.
    pub uv: Rect,
    pub scale: f32,
}

/// Fit `source` (after crop) inside or across `dest` without changing its aspect
/// ratio. `Cover` returns a rect at least as large as `dest`; `Contain` returns a
/// rect that fits entirely inside it.
pub fn fit_rect(source: Size, dest: Rect, fit: Fit, crop: Crop) -> FitOutput {
    let uv = crop.uv();
    let source_w = source.width * uv.w;
    let source_h = source.height * uv.h;

    if source_w <= f32::EPSILON || source_h <= f32::EPSILON || dest.w <= 0.0 || dest.h <= 0.0 {
        return FitOutput {
            rect: Rect::new(dest.x, dest.y, 0.0, 0.0),
            uv,
            scale: 0.0,
        };
    }

    let scale_x = dest.w / source_w;
    let scale_y = dest.h / source_h;
    let scale = match fit {
        Fit::Contain => scale_x.min(scale_y),
        Fit::Cover => scale_x.max(scale_y),
    };

    let w = source_w * scale;
    let h = source_h * scale;
    let center = dest.center();

    FitOutput {
        rect: Rect::new(center.x - w / 2.0, center.y - h / 2.0, w, h),
        uv,
        scale,
    }
}

/// Convert a fractional source rectangle into pixels. Useful for tests and for
/// platforms that only expose an integer crop region.
pub fn crop_pixels(source: Size, crop: Crop) -> Rect {
    let uv = crop.uv();
    Rect::new(
        uv.x * source.width,
        uv.y * source.height,
        uv.w * source.width,
        uv.h * source.height,
    )
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Hash)]
#[serde(rename_all = "kebab-case")]
pub enum LayoutPreset {
    #[default]
    SideBySide,
    Pip,
    FocusHost,
    FocusLaptop,
    Stack,
    Custom,
}

impl LayoutPreset {
    pub const ALL: [Self; 5] = [
        Self::SideBySide,
        Self::Pip,
        Self::FocusHost,
        Self::FocusLaptop,
        Self::Stack,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::SideBySide => "Berdampingan",
            Self::Pip => "PiP kanan bawah",
            Self::FocusHost => "Fokus Host",
            Self::FocusLaptop => "Fokus Laptop",
            Self::Stack => "Atas-bawah",
            Self::Custom => "Custom",
        }
    }

    pub const fn slug(self) -> &'static str {
        match self {
            Self::SideBySide => "side-by-side",
            Self::Pip => "pip",
            Self::FocusHost => "focus-host",
            Self::FocusLaptop => "focus-laptop",
            Self::Stack => "stack",
            Self::Custom => "custom",
        }
    }

    pub fn from_slug(slug: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|preset| preset.slug() == slug)
    }

    /// Source rectangles for this preset, in z-order with the host first.
    pub fn rects(self, canvas: CanvasSize) -> Vec<(&'static str, Rect)> {
        let w = canvas.width as f32;
        let h = canvas.height as f32;
        let full = Rect::new(0.0, 0.0, w, h);
        let gap = PRESET_GAP;

        match self {
            Self::SideBySide => {
                let half = ((w - gap) / 2.0).max(0.0);
                vec![
                    (HOST_SOURCE_ID, Rect::new(0.0, 0.0, half, h)),
                    (AGENT_SOURCE_ID, Rect::new(half + gap, 0.0, half, h)),
                ]
            }
            Self::Stack => {
                let half = ((h - gap) / 2.0).max(0.0);
                vec![
                    (HOST_SOURCE_ID, Rect::new(0.0, 0.0, w, half)),
                    (AGENT_SOURCE_ID, Rect::new(0.0, half + gap, w, half)),
                ]
            }
            Self::Pip => {
                let pip_w = (w * 0.32).max(1.0);
                let pip_h = pip_w * 9.0 / 16.0;
                vec![
                    (HOST_SOURCE_ID, full),
                    (
                        AGENT_SOURCE_ID,
                        Rect::new(
                            w - PRESET_MARGIN - pip_w,
                            h - PRESET_MARGIN - pip_h,
                            pip_w,
                            pip_h,
                        ),
                    ),
                ]
            }
            Self::FocusHost => vec![
                (HOST_SOURCE_ID, full),
                (
                    AGENT_SOURCE_ID,
                    Rect::new(
                        PRESET_MARGIN,
                        h - PRESET_MARGIN - 270.0,
                        480.0_f32.min(w / 2.0),
                        270.0_f32.min(h / 4.0),
                    ),
                ),
            ],
            Self::FocusLaptop => vec![
                (
                    HOST_SOURCE_ID,
                    Rect::new(
                        w - PRESET_MARGIN - 480.0_f32.min(w / 2.0),
                        h - PRESET_MARGIN - 270.0_f32.min(h / 4.0),
                        480.0_f32.min(w / 2.0),
                        270.0_f32.min(h / 4.0),
                    ),
                ),
                (AGENT_SOURCE_ID, full),
            ],
            Self::Custom => vec![
                (HOST_SOURCE_ID, Rect::new(0.0, 0.0, w / 2.0, h)),
                (AGENT_SOURCE_ID, Rect::new(w / 2.0, 0.0, w / 2.0, h)),
            ],
        }
    }
}

pub fn snap(value: f32, grid: f32) -> f32 {
    if grid <= 0.0 {
        value
    } else {
        (value / grid).round() * grid
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn contain_letterboxes_a_wide_source_in_a_square() {
        let out = fit_rect(
            Size::new(1920.0, 1080.0),
            Rect::new(0.0, 0.0, 500.0, 500.0),
            Fit::Contain,
            Crop::default(),
        );
        assert!((out.rect.w - 500.0).abs() < 0.01);
        assert!((out.rect.h - 281.25).abs() < 0.01);
        assert!((out.rect.y - 109.375).abs() < 0.01);
        assert!(out.rect.is_inside(Rect::new(0.0, 0.0, 500.0, 500.0)));
    }

    #[test]
    fn cover_fills_the_destination_and_may_overflow() {
        let dest = Rect::new(0.0, 0.0, 500.0, 500.0);
        let out = fit_rect(Size::new(1920.0, 1080.0), dest, Fit::Cover, Crop::default());
        assert!((out.rect.w - 888.89).abs() < 0.1);
        assert!((out.rect.h - 500.0).abs() < 0.01);
        assert!(out.rect.x < 0.0);
        assert!(out.rect.right() > dest.right());
    }

    #[test]
    fn crop_changes_effective_aspect_and_uv() {
        let source = Size::new(1920.0, 1080.0);
        let out = fit_rect(
            source,
            Rect::new(0.0, 0.0, 540.0, 540.0),
            Fit::Contain,
            Crop {
                left: 0.25,
                right: 0.25,
                ..Default::default()
            },
        );
        assert!((out.uv.w - 0.5).abs() < 0.001);
        assert!((out.rect.w - 480.0).abs() < 0.01);
        assert!((out.rect.h - 540.0).abs() < 0.01);
        let px = crop_pixels(
            source,
            Crop {
                left: 0.25,
                right: 0.25,
                ..Default::default()
            },
        );
        assert!((px.x - 480.0).abs() < 0.01);
        assert!((px.w - 960.0).abs() < 0.01);
    }

    #[test]
    fn all_presets_stay_inside_the_canvas() {
        for canvas in [CanvasSize::HD1080, CanvasSize::HD720] {
            for preset in LayoutPreset::ALL {
                for (source, rect) in preset.rects(canvas) {
                    assert!(rect.w > 0.0 && rect.h > 0.0, "{preset:?}/{source} empty");
                    assert!(
                        rect.is_inside(canvas.rect()),
                        "{preset:?}/{source} outside canvas: {rect:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn side_by_side_has_an_eight_pixel_gap() {
        let rects = LayoutPreset::SideBySide.rects(CanvasSize::HD1080);
        let host = rects[0].1;
        let agent = rects[1].1;
        assert_eq!(agent.x - host.right(), 8.0);
        assert_eq!(host.h, 1080.0);
        assert_eq!(agent.h, 1080.0);
    }

    #[test]
    fn stack_has_an_eight_pixel_gap_and_full_width() {
        let rects = LayoutPreset::Stack.rects(CanvasSize::HD1080);
        assert_eq!(rects[1].1.y - rects[0].1.bottom(), 8.0);
        assert_eq!(rects[0].1.w, 1920.0);
        assert_eq!(rects[1].1.w, 1920.0);
    }

    #[test]
    fn pip_uses_a_16_by_9_thumbnail_and_margin() {
        let rects = LayoutPreset::Pip.rects(CanvasSize::HD1080);
        let pip = rects[1].1;
        assert!((pip.w / pip.h - 16.0 / 9.0).abs() < 0.001);
        assert_eq!(1920.0 - pip.right(), PRESET_MARGIN);
        assert_eq!(1080.0 - pip.bottom(), PRESET_MARGIN);
    }

    #[test]
    fn snap_rounds_to_grid() {
        assert_eq!(snap(3.9, SNAP_GRID), 0.0);
        assert_eq!(snap(4.0, SNAP_GRID), 8.0);
        assert_eq!(snap(19.0, SNAP_GRID), 16.0);
        assert_eq!(snap(123.4, 0.0), 123.4);
    }

    #[test]
    fn degenerate_inputs_do_not_panic() {
        let out = fit_rect(
            Size::default(),
            Rect::default(),
            Fit::Cover,
            Crop::default(),
        );
        assert_eq!(out.rect.w, 0.0);
        let out = fit_rect(
            Size::new(1.0, 1.0),
            Rect::new(0.0, 0.0, 1.0, 1.0),
            Fit::Contain,
            Crop {
                left: 10.0,
                right: 10.0,
                ..Default::default()
            },
        );
        assert!(out.rect.w.is_finite());
    }

    #[test]
    fn preset_slugs_round_trip() {
        for preset in LayoutPreset::ALL {
            assert_eq!(LayoutPreset::from_slug(preset.slug()), Some(preset));
        }
        assert_eq!(LayoutPreset::from_slug("nope"), None);
    }

    proptest::proptest! {
        #[test]
        fn contain_always_fits_within_destination(
            sw in 16.0f32..8000.0,
            sh in 16.0f32..8000.0,
            dw in 16.0f32..4000.0,
            dh in 16.0f32..4000.0,
        ) {
            let dest = Rect::new(0.0, 0.0, dw, dh);
            let out = fit_rect(Size::new(sw, sh), dest, Fit::Contain, Crop::default());
            prop_assert!(out.rect.is_inside(dest));
            prop_assert!(out.rect.w > 0.0 && out.rect.h > 0.0);
        }
    }
}
