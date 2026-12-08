//! Scene model shared by the editor, compositor and storage.
//!
//! A scene is an ordered list of source rectangles on a fixed 16:9 canvas. Array
//! order is z-order (later items draw on top). The `z` field is persisted for
//! compatibility with the database schema but normalised whenever the scene is
//! edited.

use serde::{Deserialize, Serialize};

use crate::layout::{CanvasSize, Crop, Fit, LayoutPreset, Rect, SNAP_GRID, snap};

pub const HOST_SOURCE_ID: &str = "host-screen";
pub const AGENT_SOURCE_ID: &str = "agent-screen";
pub const MIN_ITEM_W: i32 = 64;
pub const MIN_ITEM_H: i32 = 36;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Rotation {
    #[default]
    #[serde(rename = "0")]
    Deg0,
    #[serde(rename = "90")]
    Deg90,
    #[serde(rename = "180")]
    Deg180,
    #[serde(rename = "270")]
    Deg270,
}

impl Rotation {
    pub const fn degrees(self) -> u16 {
        match self {
            Self::Deg0 => 0,
            Self::Deg90 => 90,
            Self::Deg180 => 180,
            Self::Deg270 => 270,
        }
    }

    pub const fn swaps_dimensions(self) -> bool {
        matches!(self, Self::Deg90 | Self::Deg270)
    }

    pub fn next(self) -> Self {
        match self {
            Self::Deg0 => Self::Deg90,
            Self::Deg90 => Self::Deg180,
            Self::Deg180 => Self::Deg270,
            Self::Deg270 => Self::Deg0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SceneItem {
    pub source_id: String,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub crop: Crop,
    pub fit: Fit,
    pub z: i32,
    pub rotation: Rotation,
    pub opacity: f32,
}

impl SceneItem {
    pub fn new(source_id: impl Into<String>, rect: Rect) -> Self {
        Self {
            source_id: source_id.into(),
            x: rect.x.round() as i32,
            y: rect.y.round() as i32,
            w: rect.w.round() as i32,
            h: rect.h.round() as i32,
            crop: Crop::default(),
            fit: Fit::Contain,
            z: 0,
            rotation: Rotation::Deg0,
            opacity: 1.0,
        }
    }

    pub fn rect(&self) -> Rect {
        Rect::new(self.x as f32, self.y as f32, self.w as f32, self.h as f32)
    }

    pub fn set_rect(&mut self, rect: Rect, snap_to_grid: bool) {
        let (x, y, w, h) = if snap_to_grid {
            (
                snap(rect.x, SNAP_GRID),
                snap(rect.y, SNAP_GRID),
                snap(rect.w, SNAP_GRID),
                snap(rect.h, SNAP_GRID),
            )
        } else {
            (rect.x, rect.y, rect.w, rect.h)
        };
        self.x = x.round() as i32;
        self.y = y.round() as i32;
        self.w = w.round() as i32;
        self.h = h.round() as i32;
    }

    /// Keep the item wholly inside the canvas, shrinking if necessary.
    pub fn clamp_to(&mut self, canvas: CanvasSize) {
        let cw = canvas.width as i32;
        let ch = canvas.height as i32;
        self.w = self.w.clamp(MIN_ITEM_W.min(cw), cw);
        self.h = self.h.clamp(MIN_ITEM_H.min(ch), ch);
        self.x = self.x.clamp(0, (cw - self.w).max(0));
        self.y = self.y.clamp(0, (ch - self.h).max(0));
        self.opacity = self.opacity.clamp(0.0, 1.0);
        self.crop = self.crop.sanitized();
    }

    pub fn move_by(&mut self, dx: i32, dy: i32, canvas: CanvasSize, snap_to_grid: bool) {
        let mut rect = self.rect();
        rect.x += dx as f32;
        rect.y += dy as f32;
        self.set_rect(rect, snap_to_grid);
        self.clamp_to(canvas);
    }

    pub fn resize_to(&mut self, w: f32, h: f32, canvas: CanvasSize, keep_aspect: bool) {
        let aspect = if self.h > 0 {
            self.w as f32 / self.h as f32
        } else {
            16.0 / 9.0
        };
        let mut width = w.max(MIN_ITEM_W as f32);
        let mut height = h.max(MIN_ITEM_H as f32);
        if keep_aspect {
            if width / height > aspect {
                width = height * aspect;
            } else {
                height = width / aspect;
            }
        }
        let rect = Rect::new(self.x as f32, self.y as f32, width, height);
        self.set_rect(rect, false);
        self.clamp_to(canvas);
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Scene {
    pub id: String,
    pub name: String,
    pub preset: LayoutPreset,
    pub canvas: CanvasSize,
    pub items: Vec<SceneItem>,
}

impl Default for Scene {
    fn default() -> Self {
        Self::from_preset(
            "default",
            "Side-by-side",
            LayoutPreset::SideBySide,
            CanvasSize::HD1080,
        )
    }
}

impl Scene {
    pub fn from_preset(
        id: impl Into<String>,
        name: impl Into<String>,
        preset: LayoutPreset,
        canvas: CanvasSize,
    ) -> Self {
        let mut scene = Self {
            id: id.into(),
            name: name.into(),
            preset,
            canvas,
            items: Vec::new(),
        };
        scene.apply_preset(preset);
        scene
    }

    /// Re-apply a preset, preserving crop/fit settings for sources that survive.
    pub fn apply_preset(&mut self, preset: LayoutPreset) {
        let existing: Vec<(String, Crop, Fit, Rotation, f32)> = self
            .items
            .iter()
            .map(|item| {
                (
                    item.source_id.clone(),
                    item.crop,
                    item.fit,
                    item.rotation,
                    item.opacity,
                )
            })
            .collect();

        self.items = preset
            .rects(self.canvas)
            .into_iter()
            .enumerate()
            .map(|(index, (source_id, rect))| {
                let mut item = SceneItem::new(source_id, rect);
                if let Some((_, crop, fit, rotation, opacity)) = existing
                    .iter()
                    .find(|(existing_id, ..)| existing_id == source_id)
                {
                    item.crop = *crop;
                    item.fit = *fit;
                    item.rotation = *rotation;
                    item.opacity = *opacity;
                }
                item.z = index as i32;
                item.clamp_to(self.canvas);
                item
            })
            .collect();
        self.preset = preset;
        self.normalize_z();
    }

    pub fn normalize_z(&mut self) {
        for (index, item) in self.items.iter_mut().enumerate() {
            item.z = index as i32;
        }
    }

    pub fn item(&self, source_id: &str) -> Option<&SceneItem> {
        self.items.iter().find(|item| item.source_id == source_id)
    }

    pub fn item_mut(&mut self, source_id: &str) -> Option<&mut SceneItem> {
        self.items
            .iter_mut()
            .find(|item| item.source_id == source_id)
    }

    pub fn hit_test(&self, point: crate::layout::Point) -> Option<usize> {
        self.items
            .iter()
            .enumerate()
            .rev()
            .find_map(|(index, item)| item.rect().contains(point).then_some(index))
    }

    pub fn bring_to_front(&mut self, index: usize) {
        if index < self.items.len() {
            let item = self.items.remove(index);
            self.items.push(item);
            self.normalize_z();
        }
    }

    pub fn clamp_all(&mut self) {
        for item in &mut self.items {
            item.clamp_to(self.canvas);
        }
        self.normalize_z();
    }

    pub fn set_canvas(&mut self, canvas: CanvasSize) {
        self.canvas = canvas;
        self.clamp_all();
    }

    /// A short, human-readable summary for scene cards.
    pub fn summary(&self) -> String {
        format!(
            "{}×{} · {} sumber",
            self.canvas.width,
            self.canvas.height,
            self.items.len()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_scene_is_two_sources_side_by_side() {
        let scene = Scene::default();
        assert_eq!(scene.items.len(), 2);
        assert_eq!(scene.items[0].source_id, HOST_SOURCE_ID);
        assert_eq!(scene.items[1].source_id, AGENT_SOURCE_ID);
        assert!(scene.items[0].rect().is_inside(scene.canvas.rect()));
        assert!(scene.items[1].rect().is_inside(scene.canvas.rect()));
        assert_eq!(scene.items[0].z, 0);
        assert_eq!(scene.items[1].z, 1);
    }

    #[test]
    fn preset_changes_rects_but_preserves_fit_and_crop() {
        let mut scene = Scene::default();
        scene.items[0].fit = Fit::Cover;
        scene.items[0].crop.left = 0.1;
        scene.apply_preset(LayoutPreset::Pip);
        assert_eq!(scene.items[0].fit, Fit::Cover);
        assert!((scene.items[0].crop.left - 0.1).abs() < f32::EPSILON);
        assert_eq!(scene.preset, LayoutPreset::Pip);
        assert!(scene.items[1].rect().is_inside(scene.canvas.rect()));
    }

    #[test]
    fn drag_snaps_to_eight_pixels_and_clamps() {
        let mut scene = Scene::default();
        let canvas = scene.canvas;
        let item = &mut scene.items[0];
        item.move_by(13, 5, canvas, true);
        assert_eq!(item.x % 8, 0);
        assert_eq!(item.y % 8, 0);
        item.move_by(-10_000, -10_000, canvas, true);
        assert_eq!((item.x, item.y), (0, 0));
        item.move_by(10_000, 10_000, canvas, true);
        assert_eq!(item.x + item.w, canvas.width as i32);
        assert_eq!(item.y, canvas.height as i32 - item.h);
    }

    #[test]
    fn resize_enforces_minimum_size_and_canvas_bounds() {
        let mut scene = Scene::default();
        let item = &mut scene.items[0];
        item.resize_to(1.0, 1.0, scene.canvas, false);
        assert_eq!(item.w, MIN_ITEM_W);
        assert_eq!(item.h, MIN_ITEM_H);
        item.resize_to(5000.0, 5000.0, scene.canvas, false);
        assert_eq!(item.x + item.w, scene.canvas.width as i32);
        assert_eq!(item.y + item.h, scene.canvas.height as i32);
    }

    #[test]
    fn hit_test_prefers_the_topmost_item() {
        let scene = Scene::default();
        let host = scene.item(HOST_SOURCE_ID).unwrap().rect();
        let point = crate::layout::Point::new(host.x + 10.0, host.y + 10.0);
        assert_eq!(scene.hit_test(point), Some(0));
        let outside = crate::layout::Point::new(1919.0, 1079.0);
        assert_eq!(scene.hit_test(outside), Some(1));
        assert_eq!(scene.hit_test(crate::layout::Point::new(-1.0, 0.0)), None);
    }

    #[test]
    fn bring_to_front_reorders_and_normalizes_z() {
        let mut scene = Scene::default();
        scene.bring_to_front(0);
        assert_eq!(scene.items[0].source_id, AGENT_SOURCE_ID);
        assert_eq!(scene.items[0].z, 0);
        assert_eq!(scene.items[1].z, 1);
    }

    #[test]
    fn scene_round_trips_through_json() {
        let scene = Scene::default();
        let json = serde_json::to_string_pretty(&scene).unwrap();
        let restored: Scene = serde_json::from_str(&json).unwrap();
        assert_eq!(scene, restored);
    }

    #[test]
    fn shrinking_canvas_clamps_items() {
        let mut scene = Scene::default();
        scene.set_canvas(CanvasSize::HD720);
        assert!(
            scene
                .items
                .iter()
                .all(|item| item.rect().is_inside(scene.canvas.rect()))
        );
    }

    #[test]
    fn rotation_metadata_is_stable() {
        assert!(Rotation::Deg90.swaps_dimensions());
        assert!(!Rotation::Deg180.swaps_dimensions());
        assert_eq!(Rotation::Deg270.next(), Rotation::Deg0);
        assert_eq!(Rotation::Deg0.degrees(), 0);
    }
}
