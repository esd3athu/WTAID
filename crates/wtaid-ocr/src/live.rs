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
    /// Window-space rectangle to keep from each captured frame; a zero width
    /// or height means the whole window.
    region: Arc<Mutex<Region>>,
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
        let requested = self
            .flags
            .region
            .lock()
            .map(|region| *region)
            .unwrap_or(Region {
                x: 0,
                y: 0,
                width: 0,
                height: 0,
            });
        let Some(roi) = clip_region(requested, width, height) else {
            return Ok(());
        };
        let buffer = frame.buffer()?;
        let mut owned = Vec::new();
        let rgba = buffer.as_nopadding_buffer(&mut owned);
        let stride = width as usize * 4;
        let row_bytes = roi.width as usize * 4;
        let total = row_bytes * roi.height as usize;
        if rgba.len() < stride * height as usize {
            return Ok(());
        }
        if let Ok(mut latest) = self.flags.latest.lock() {
            // Reuse the previous allocation when nobody is reading it: the
            // worker asks for a frame a few times a second and a fresh copy
            // per captured frame adds up.
            if let Some(existing) = latest.as_mut().and_then(Arc::get_mut) {
                if existing.width == roi.width
                    && existing.height == roi.height
                    && existing.rgba.len() == total
                {
                    for (row, chunk) in existing.rgba.chunks_exact_mut(row_bytes).enumerate() {
                        let start = (roi.y as usize + row) * stride + roi.x as usize * 4;
                        chunk.copy_from_slice(&rgba[start..start + row_bytes]);
                    }
                    existing.region = roi;
                    existing.window_width = width;
                    existing.window_height = height;
                    return Ok(());
                }
            }
            let mut pixels = Vec::with_capacity(total);
            for row in 0..roi.height as usize {
                let start = (roi.y as usize + row) * stride + roi.x as usize * 4;
                pixels.extend_from_slice(&rgba[start..start + row_bytes]);
            }
            *latest = Some(Arc::new(Frame {
                region: roi,
                width: roi.width,
                height: roi.height,
                window_width: width,
                window_height: height,
                rgba: pixels,
            }));
        }
        Ok(())
    }

    fn on_closed(&mut self) -> Result<(), Self::Error> {
        self.flags.closed.store(true, Ordering::Relaxed);
        Ok(())
    }
}

/// Clip a requested window-space region to the captured frame. A region with
/// zero width or height means the whole window.
fn clip_region(requested: Region, width: u32, height: u32) -> Option<Region> {
    if width == 0 || height == 0 {
        return None;
    }
    if requested.width == 0 || requested.height == 0 {
        return Some(Region {
            x: 0,
            y: 0,
            width,
            height,
        });
    }
    if requested.x >= width || requested.y >= height {
        return None;
    }
    let width = requested.width.min(width - requested.x);
    let height = requested.height.min(height - requested.y);
    (width > 0 && height > 0).then_some(Region {
        x: requested.x,
        y: requested.y,
        width,
        height,
    })
}

/// One long-lived capture session for a window title.
pub struct LiveCapture {
    latest: Arc<Mutex<Option<Arc<Frame>>>>,
    region: Arc<Mutex<Region>>,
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
        Self::start_region(
            title,
            Region {
                x: 0,
                y: 0,
                width: 0,
                height: 0,
            },
        )
    }

    /// Start capturing while keeping only `region` of each frame. The
    /// coordinates are in the captured window's pixels and are clipped to it.
    ///
    /// # Errors
    ///
    /// Propagates window lookup and Graphics Capture setup errors.
    pub fn start_region(title: &str, region: Region) -> Result<Self, OcrError> {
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
        let shared_region = Arc::new(Mutex::new(region));
        let closed = Arc::new(AtomicBool::new(false));
        let flags = Flags {
            latest: latest.clone(),
            region: shared_region.clone(),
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
            region: shared_region,
            closed,
            control: Some(control),
        })
    }

    /// Change the kept region of subsequent frames. Clears the cached frame so
    /// a caller never interprets pixels from the previous region as the new
    /// one.
    pub fn set_region(&self, region: Region) {
        let Ok(mut current) = self.region.lock() else {
            return;
        };
        if *current != region {
            *current = region;
            if let Ok(mut latest) = self.latest.lock() {
                *latest = None;
            }
        }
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
