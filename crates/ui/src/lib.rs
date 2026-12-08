//! Native desktop UI for DuoCast.

mod app;
mod dialogs;
mod preview;
mod screens;
mod theme;
mod widgets;

pub use app::{Bootstrap, DuoCastApp, Screen, ToastKind, install};
pub use theme::{ACCENT, BG, LINE, LIVE, MUTED, PANEL, PANEL_2, SUCCESS, TEXT, WARNING};
