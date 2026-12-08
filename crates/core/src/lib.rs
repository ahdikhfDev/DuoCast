//! Domain layer for DuoCast.
//!
//! This crate deliberately has no platform, UI, network or codec dependencies. It
//! owns the pieces that must stay deterministic and testable: configuration,
//! layout maths, the scene model, protocol-independent error codes, room/pairing
//! identifiers, and the synthetic test pattern used before capture exists.

pub mod config;
pub mod error;
pub mod ids;
pub mod layout;
pub mod paths;
pub mod redact;
pub mod scene;
pub mod state;
pub mod stats;
pub mod test_pattern;

pub use config::{Config, LoadOutcome};
pub use error::{ErrorCode, UiError};
pub use layout::{CanvasSize, Crop, Fit, LayoutPreset, Point, Rect, Size};
pub use scene::{AGENT_SOURCE_ID, HOST_SOURCE_ID, Scene, SceneItem};
pub use state::{AppMode, AppPhase};
