//! The platform host: one window, its message loop and the renderer.
//!
//! Windows uses a native popup window composited with Direct2D through
//! DirectComposition. Everywhere else there is no host yet; the settings window
//! and the rest of the workspace still build, the overlay reports that it is
//! Windows-only.

#[cfg(not(windows))]
pub mod stub;
#[cfg(windows)]
pub mod win;

#[cfg(not(windows))]
pub use stub as platform;
#[cfg(windows)]
pub use win as platform;

use crate::ui::{Pos2, Ui, Vec2};

/// How the overlay window starts up.
#[derive(Debug, Clone)]
pub struct Options {
    pub title: String,
    /// Top left corner in screen points.
    pub position: Pos2,
    /// Client area in points.
    pub size: Vec2,
    /// Start with the mouse passing through to the game.
    pub click_through: bool,
}

/// What a frame wants the host to do after the callback returns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameRequest {
    /// Nothing changed: keep the previously presented frame and skip drawing.
    Skip,
    /// Draw and present this frame (a hidden HUD presents an empty frame once).
    Draw,
}

/// Open the overlay window and call `frame` until it closes.
///
/// # Errors
///
/// Propagates window, device and compositor creation errors.
pub fn run<F>(options: Options, mut frame: F) -> anyhow::Result<()>
where
    F: FnMut(&mut Ui<'_>) -> FrameRequest,
{
    platform::run(options, |ui| frame(ui))
}
