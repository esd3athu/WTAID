//! Placeholder host for macOS and Linux.
//!
//! The overlay is a Windows program: it needs a layered, click-through window
//! composited over the game and a read-only capture of the game window. The
//! rest of the workspace still builds and tests everywhere, so this module
//! keeps the types the HUD code names and fails cleanly when the overlay is
//! actually started.

use crate::host::{FrameRequest, Options};
use crate::ui::Ui;

/// Bitmap handle; there is no renderer to own one.
#[derive(Clone, Copy, Debug)]
pub struct Bitmap;

pub fn run<F>(_options: Options, _frame: F) -> anyhow::Result<()>
where
    F: FnMut(&mut Ui<'_>) -> FrameRequest,
{
    anyhow::bail!("the WTAID overlay is Windows-only for now")
}
