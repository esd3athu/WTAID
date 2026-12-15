//! Persistent Windows Graphics Capture session.
//!
//! `xcap` opens a new capture session for every `capture_image` call. That is
//! fine for the picker, but the text worker captures several times a second
//! for hours, and the repeated Direct3D/WGC setup slowly grows the process.
//! This module keeps one session alive and publishes the latest frame.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use windows_capture::capture::{
    CaptureControl, Context, GraphicsCaptureApiError, GraphicsCaptureApiHandler,
};
use windows_capture::frame::Frame as WcFrame;
use windows_capture::graphics_capture_api::InternalCaptureControl;
use windows_capture::settings::{
    ColorFormat, CursorCaptureSettings, DirtyRegionSettings, DrawBorderSettings,
    MinimumUpdateIntervalSettings, SecondaryWindowSettings, Settings,
};
use windows_capture::window::Window;

use crate::{Frame, OcrError, Region};

type Error = Box<dyn std::error::Error + Send + Sync>;

struct Flags {
    latest: Arc<Mutex<Option<Arc<Frame>>>>,
    closed: Arc<AtomicBool>,
}

struct Handler {
    flags: Flags,
}

impl GraphicsCaptureApiHandler for Handler {
    type Flags = Flags;
    type Error = Error;

    fn new(ctx: Context<Self::Flags>) -> Result<Self, Self::Error> {
        Ok(Self { flags: ctx.flags })
    }

    fn on_frame_arrived(
        &mut self,
        frame: &mut WcFrame<'_>,
        _control: InternalCaptureControl,
    ) -> Result<(), Self::Error> {
        let width = frame.width();
        let height = frame.height();
        let buffer = frame.buffer()?;
        let mut owned = Vec::new();
        let rgba = buffer.as_nopadding_buffer(&mut owned);
        if let Ok(mut latest) = self.flags.latest.lock() {
            // Reuse the previous allocation when nobody is reading it: the
            // worker asks for a frame a few times a second and a fresh 8 MB
            // copy per captured frame adds up.
            if let Some(existing) = latest.as_mut().and_then(Arc::get_mut) {
                if existing.rgba.len() == rgba.len() {
                    existing.rgba.copy_from_slice(rgba);
                    existing.width = width;
                    existing.height = height;
                    existing.region = Region {
                        x: 0,
                        y: 0,
                        width,
                        height,
                    };
                    return Ok(());
                }
            }
            *latest = Some(Arc::new(Frame {
                region: Region {
                    x: 0,
                    y: 0,
                    width,
                    height,
                },
                width,
                height,
                rgba: rgba.to_vec(),
            }));
        }
        Ok(())
    }

    fn on_closed(&mut self) -> Result<(), Self::Error> {
        self.flags.closed.store(true, Ordering::Relaxed);
        Ok(())
    }
}

/// One long-lived capture session for a window title.
pub struct LiveCapture {
    latest: Arc<Mutex<Option<Arc<Frame>>>>,
    closed: Arc<AtomicBool>,
    control: Option<CaptureControl<Handler, Error>>,
}

impl LiveCapture {
    /// Start capturing the first window whose title contains `title`.
    ///
    /// # Errors
    ///
    /// Propagates window lookup and Graphics Capture setup errors.
    pub fn start(title: &str) -> Result<Self, OcrError> {
        let needle = title.trim().to_lowercase();
        let window = Window::enumerate()
            .map_err(|error| OcrError::Capture(error.to_string()))?
            .into_iter()
            .filter(|window| window.is_valid())
            .filter(|window| {
                window
                    .title()
                    .map(|title| title.to_lowercase().contains(&needle))
                    .unwrap_or(false)
            })
            .max_by_key(|window| {
                i64::from(window.width().unwrap_or(0)) * i64::from(window.height().unwrap_or(0))
            })
            .ok_or_else(|| OcrError::NoWindow(title.to_string()))?;
        let latest = Arc::new(Mutex::new(None));
        let closed = Arc::new(AtomicBool::new(false));
        let flags = Flags {
            latest: latest.clone(),
            closed: closed.clone(),
        };
        let settings = Settings::new(
            window,
            CursorCaptureSettings::WithoutCursor,
            DrawBorderSettings::WithoutBorder,
            SecondaryWindowSettings::Default,
            MinimumUpdateIntervalSettings::Custom(Duration::from_millis(200)),
            DirtyRegionSettings::Default,
            ColorFormat::Rgba8,
            flags,
        );
        let control = <Handler as GraphicsCaptureApiHandler>::start_free_threaded(settings)
            .map_err(|error: GraphicsCaptureApiError<Error>| {
                OcrError::Capture(error.to_string())
            })?;
        Ok(Self {
            latest,
            closed,
            control: Some(control),
        })
    }

    /// Latest complete frame, if a new one has arrived.
    ///
    /// The frame is shared rather than copied: callers only crop a small
    /// region from it.
    #[must_use]
    pub fn frame(&self) -> Option<Arc<Frame>> {
        if self.closed.load(Ordering::Relaxed) {
            return None;
        }
        self.latest
            .lock()
            .ok()
            .and_then(|frame| frame.as_ref().map(Arc::clone))
    }

    /// True when the captured window has closed.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Relaxed)
    }
}

impl Drop for LiveCapture {
    fn drop(&mut self) {
        if let Some(control) = self.control.take() {
            let _ = control.stop();
        }
    }
}
