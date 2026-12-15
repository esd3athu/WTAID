//! Read-only window capture and OCR for wtaid.
//!
//! On Windows the game window is captured with Windows Graphics Capture (so the
//! overlay itself is never in the image), a rectangular region is cropped, and
//! Windows.Media.Ocr recognises its text. Nothing is uploaded; the pixels stay
//! in the process.
//!
//! Other platforms compile to a stub that reports `Unsupported`, keeping the
//! workspace testable without WinRT.
//!
//! # Example
//!
//! ```no_run
//! use wtaid_ocr::{Region, capture_and_recognize};
//! let region = Region::parse("100,100,400,60").expect("region");
//! let preview = capture_and_recognize("War Thunder", region).expect("OCR");
//! println!("{}", preview.text);
//! ```

#[cfg(windows)]
mod live;
#[cfg(windows)]
pub use live::LiveCapture;

/// Not on Windows: no persistent capture is available.
#[cfg(not(windows))]
#[derive(Debug)]
pub struct LiveCapture;

#[cfg(not(windows))]
impl LiveCapture {
    /// Unavailable outside Windows.
    ///
    /// # Errors
    ///
    /// Always returns [`OcrError::Capture`].
    pub fn start(_title: &str) -> Result<Self, OcrError> {
        Self::start_region(
            _title,
            Region {
                x: 0,
                y: 0,
                width: 0,
                height: 0,
            },
        )
    }

    /// Unavailable outside Windows.
    ///
    /// # Errors
    ///
    /// Always returns [`OcrError::Capture`].
    pub fn start_region(_title: &str, _region: Region) -> Result<Self, OcrError> {
        Err(OcrError::Capture(
            "persistent capture is Windows-only".to_string(),
        ))
    }

    /// No-op outside Windows.
    pub fn set_region(&self, _region: Region) {}

    /// No frame outside Windows.
    #[must_use]
    pub fn frame(&self) -> Option<std::sync::Arc<Frame>> {
        None
    }

    /// Always closed outside Windows.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        true
    }
}

use std::path::Path;

/// A crop inside the captured window, in physical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Region {
    /// Left edge.
    pub x: u32,
    /// Top edge.
    pub y: u32,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
}

impl Region {
    /// Parse `x,y,width,height`.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split(',').map(|part| part.trim().parse::<u32>());
        let x = parts.next()?.ok()?;
        let y = parts.next()?.ok()?;
        let width = parts.next()?.ok()?;
        let height = parts.next()?.ok()?;
        if parts.next().is_some() || width == 0 || height == 0 {
            return None;
        }
        Some(Self {
            x,
            y,
            width,
            height,
        })
    }
}

/// One captured crop and its text.
#[derive(Debug, Clone, PartialEq)]
pub struct Preview {
    /// The region that was captured.
    pub region: Region,
    /// Width of `rgba`.
    pub width: u32,
    /// Height of `rgba`.
    pub height: u32,
    /// Cropped RGBA pixels, row-major, 4 bytes per pixel.
    pub rgba: Vec<u8>,
    /// Recognised text, trimmed.
    pub text: String,
    /// OCR language used, when it could be determined.
    pub language: Option<String>,
    /// Preprocessing variant that produced the text.
    pub variant: Option<String>,
}

impl Preview {
    /// Save the crop as a PNG for debugging.
    ///
    /// # Errors
    ///
    /// Returns [`OcrError::Preview`] when the pixels do not match the size or
    /// the file cannot be written.
    pub fn save_png(&self, path: &Path) -> Result<(), OcrError> {
        save_rgba_png(path, self.width, self.height, &self.rgba)
    }
}

fn save_rgba_png(path: &Path, width: u32, height: u32, rgba: &[u8]) -> Result<(), OcrError> {
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|pixels| pixels.checked_mul(4))
        .unwrap_or(usize::MAX);
    if rgba.len() < expected {
        return Err(OcrError::Preview("invalid RGBA buffer".to_string()));
    }
    image::save_buffer(path, rgba, width, height, image::ColorType::Rgba8)
        .map_err(|error| OcrError::Preview(error.to_string()))
}

/// A captured region, without any recognition.
#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    /// The region that was captured.
    pub region: Region,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Full captured window width in pixels, even when only a region is kept.
    pub window_width: u32,
    /// Full captured window height in pixels, even when only a region is kept.
    pub window_height: u32,
    /// RGBA pixels, row-major, 4 bytes per pixel.
    pub rgba: Vec<u8>,
}

impl Frame {
    /// Cut a sub-rectangle out of this frame, copying only the pixels inside.
    /// Returns `None` when the rectangle is empty or outside the frame.
    #[must_use]
    pub fn crop(&self, x: u32, y: u32, width: u32, height: u32) -> Option<Self> {
        let right = x.checked_add(width)?;
        let bottom = y.checked_add(height)?;
        let row_bytes = usize::try_from(width).ok()?.checked_mul(4)?;
        let needed = usize::try_from(width)
            .ok()?
            .checked_mul(usize::try_from(height).ok()?)?;
        if width == 0
            || height == 0
            || right > self.width
            || bottom > self.height
            || self.rgba.len() < needed.checked_mul(4)?
        {
            return None;
        }
        let mut rgba = Vec::with_capacity(needed * 4);
        for row in y..bottom {
            let start = usize::try_from(row)
                .ok()?
                .checked_mul(self.width as usize)?
                .checked_add(x as usize)?
                * 4;
            rgba.extend_from_slice(&self.rgba[start..start + row_bytes]);
        }
        Some(Self {
            region: Region {
                x: self.region.x.saturating_add(x),
                y: self.region.y.saturating_add(y),
                width,
                height,
            },
            width,
            height,
            window_width: self.window_width,
            window_height: self.window_height,
            rgba,
        })
    }

    /// Load a PNG as a frame, for offline calibration and tests.
    ///
    /// # Errors
    ///
    /// Returns [`OcrError::Preview`] when the file is not a readable image.
    pub fn from_png(path: &Path) -> Result<Self, OcrError> {
        let image = image::open(path).map_err(|error| OcrError::Preview(error.to_string()))?;
        let rgba = image.to_rgba8();
        let (width, height) = rgba.dimensions();
        Ok(Self {
            region: Region {
                x: 0,
                y: 0,
                width,
                height,
            },
            width,
            height,
            window_width: width,
            window_height: height,
            rgba: rgba.into_raw(),
        })
    }

    /// Save the crop as a PNG for debugging.
    ///
    /// # Errors
    ///
    /// Returns [`OcrError::Preview`] when the pixels do not match the size or
    /// the file cannot be written.
    pub fn save_png(&self, path: &Path) -> Result<(), OcrError> {
        save_rgba_png(path, self.width, self.height, &self.rgba)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum OcrError {
    #[error("OCR is Windows-only in this build")]
    Unsupported,
    #[error("no visible window matching {0:?}")]
    NoWindow(String),
    #[error("region {0} does not fit the captured window")]
    Region(String),
    #[error("window capture failed: {0}")]
    Capture(String),
    #[error("OCR failed: {0}")]
    Ocr(String),
    #[error("preview failed: {0}")]
    Preview(String),
}

/// Whether OCR is available in this build.
#[must_use]
pub fn available() -> bool {
    cfg!(windows)
}

/// Capture a region of a window and recognize its text.
///
/// `window_title` is a case-insensitive substring; the largest visible matching
/// window wins (the launcher and the game often share a name).
///
/// Every installed OCR engine and every preprocessing variant is tried, and the
/// text with the highest score wins; see [`analyze`] for the details.
///
/// # Errors
///
/// See [`OcrError`].
pub fn capture_and_recognize(window_title: &str, region: Region) -> Result<Preview, OcrError> {
    analyze(window_title, region, &[], None).map(|analysis| analysis.preview)
}

/// The same as [`capture_and_recognize`], limited to comma-separated OCR
/// language tags such as `"ru-RU"` or `"ru,en"`.
///
/// `None` means every installed language, falling back to the user profile
/// languages.
///
/// # Errors
///
/// See [`OcrError`].
pub fn capture_and_recognize_with_language(
    window_title: &str,
    region: Region,
    language: Option<&str>,
) -> Result<Preview, OcrError> {
    let languages = parse_languages(language.unwrap_or_default());
    analyze(window_title, region, &languages, None).map(|analysis| analysis.preview)
}

/// Split `"ru-RU, en"` into tags, ignoring blanks.
#[must_use]
pub fn parse_languages(text: &str) -> Vec<String> {
    text.split(',')
        .map(str::trim)
        .filter(|tag| !tag.is_empty())
        .map(str::to_string)
        .collect()
}

/// One OCR attempt: an engine language and a preprocessing variant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    /// Language tag of the engine, when it was known.
    pub language: Option<String>,
    /// Preprocessing variant label, e.g. `adaptive`.
    pub variant: String,
    /// Recognised text, trimmed.
    pub text: String,
    /// Ranking score; higher is better.
    pub score: u32,
}

/// Capture and recognition results, including every attempt.
#[derive(Debug, Clone, PartialEq)]
pub struct Analysis {
    /// The best attempt; `text` is empty when nothing was recognised.
    pub preview: Preview,
    /// All attempts, best first.
    pub candidates: Vec<Candidate>,
    /// Preprocessing variant labels that were tried, in order.
    pub variants: Vec<String>,
    /// Engine language tags that were used; `None` is the user profile engine.
    pub engines: Vec<Option<String>>,
}

/// Capture a region of a window without recognising anything.
///
/// `window_title` is a case-insensitive substring; the largest visible matching
/// window wins (the launcher and the game often share a name).
///
/// # Errors
///
/// See [`OcrError`]; outside Windows this is always
/// [`OcrError::Unsupported`].
pub fn capture(window_title: &str, region: Region) -> Result<Frame, OcrError> {
    #[cfg(windows)]
    {
        windows_impl::capture_frame(window_title, region)
    }
    #[cfg(not(windows))]
    {
        let _ = (window_title, region);
        Err(OcrError::Unsupported)
    }
}

/// Capture the whole game window, without cropping.
///
/// The returned frame's region is `0,0,width,height`, and the coordinates are
/// the same space [`capture`] uses, so a rectangle picked on this frame can be
/// saved as a search region directly.
///
/// # Errors
///
/// See [`OcrError`]; outside Windows this is always
/// [`OcrError::Unsupported`].
pub fn capture_window(window_title: &str) -> Result<Frame, OcrError> {
    #[cfg(windows)]
    {
        windows_impl::capture_window(window_title)
    }
    #[cfg(not(windows))]
    {
        let _ = window_title;
        Err(OcrError::Unsupported)
    }
}

/// Capture, preprocess and recognise, keeping every attempt for calibration.
///
/// `languages` limits the engines; an empty slice means every installed
/// language. `dump` writes the preprocessing variants as PNGs, named
/// `00-raw.png`, `01-gray.png` and so on.
///
/// Windows OCR is tried with each engine on each variant. A candidate's score
/// counts letters and digits, costs one point per punctuation mark, and adds a
/// point per Cyrillic letter when the engine's language is Cyrillic too; the
/// highest score wins.
///
/// # Errors
///
/// See [`OcrError`].
pub fn analyze(
    window_title: &str,
    region: Region,
    languages: &[String],
    dump: Option<&Path>,
) -> Result<Analysis, OcrError> {
    #[cfg(windows)]
    {
        windows_impl::analyze(window_title, region, languages, dump)
    }
    #[cfg(not(windows))]
    {
        let _ = (window_title, region, languages, dump);
        Err(OcrError::Unsupported)
    }
}

/// Installed Windows OCR recognizer languages, e.g. `["en-US", "ru-RU"]`.
///
/// # Errors
///
/// Returns [`OcrError::Unsupported`] outside Windows.
pub fn languages() -> Result<Vec<String>, OcrError> {
    #[cfg(windows)]
    {
        windows_impl::languages()
    }
    #[cfg(not(windows))]
    {
        Err(OcrError::Unsupported)
    }
}

#[cfg(any(windows, test))]
fn normalize_text(text: &str) -> String {
    text.replace("\r\n", "\n")
        .replace('\r', "\n")
        .trim()
        .to_string()
}

#[cfg(any(windows, test))]
#[derive(Debug, Clone, PartialEq, Eq)]
struct Variant {
    label: &'static str,
    width: u32,
    height: u32,
    bgra: Vec<u8>,
}

#[cfg(any(windows, test))]
fn preprocess(rgba: &[u8], width: u32, height: u32) -> Vec<Variant> {
    let mut variants = Vec::new();
    if width == 0 || height == 0 || rgba.len() < width as usize * height as usize * 4 {
        return variants;
    }

    variants.push(Variant {
        label: "raw",
        width,
        height,
        bgra: rgba_to_bgra(rgba),
    });

    let gray = grayscale(rgba);
    let stretched = stretch(&gray);
    let factor = upscale_factor(width, height);

    let (gray_up, gray_width, gray_height) = resize_gray(
        &stretched,
        width,
        height,
        factor,
        image::imageops::FilterType::Triangle,
    );
    variants.push(gray_variant("gray", &gray_up, gray_width, gray_height));
    let inverted = invert(&gray_up);
    variants.push(gray_variant(
        "gray-inverted",
        &inverted,
        gray_width,
        gray_height,
    ));

    let adaptive = adaptive_threshold(&gray_up, gray_width, gray_height, 8);
    if adaptive.len() == gray_up.len() {
        variants.push(gray_variant("adaptive", &adaptive, gray_width, gray_height));
        let inverted = invert(&adaptive);
        variants.push(gray_variant(
            "adaptive-inverted",
            &inverted,
            gray_width,
            gray_height,
        ));
    }

    // The HUD draws dark text with a soft glow over a smooth sky gradient.
    // Subtracting a blurred copy removes the gradient and keeps whole glyphs;
    // thresholding the difference cuts the glow away instead of letting OCR
    // binarise it into blobs that merge neighbouring letters. A small share of
    // the difference is used, because the glow is a large part of the signal.
    let blurred = box_blur(&gray, width, height, (height / 3).max(8) as usize);
    let difference: Vec<u8> = blurred
        .iter()
        .zip(&gray)
        .map(|(background, &value)| background.saturating_sub(value))
        .collect();
    let high = i32::from(value_at_percentile(&difference, 0.98)).max(1);
    for (label, inverted_label, share) in [
        ("shape", "shape-inverted", 0.6_f32),
        ("shape-light", "shape-light-inverted", 0.75),
    ] {
        let threshold = (high as f32 * share) as i32;
        let threshold = threshold.clamp(8, 80);
        let binary: Vec<u8> = difference
            .iter()
            .map(|&value| {
                if i32::from(value) >= threshold {
                    0
                } else {
                    255
                }
            })
            .collect();
        let (shape, shape_width, shape_height) = resize_gray(
            &binary,
            width,
            height,
            factor,
            image::imageops::FilterType::Triangle,
        );
        variants.push(gray_variant(label, &shape, shape_width, shape_height));
        let inverted = invert(&shape);
        variants.push(gray_variant(
            inverted_label,
            &inverted,
            shape_width,
            shape_height,
        ));
    }

    let threshold = otsu(&stretched);
    let binary: Vec<u8> = stretched
        .iter()
        .map(|&value| if value > threshold { 255 } else { 0 })
        .collect();
    let (binary_up, binary_width, binary_height) = resize_gray(
        &binary,
        width,
        height,
        factor,
        image::imageops::FilterType::Nearest,
    );
    variants.push(gray_variant(
        "binary",
        &binary_up,
        binary_width,
        binary_height,
    ));
    let inverted_binary = invert(&binary_up);
    variants.push(gray_variant(
        "binary-inverted",
        &inverted_binary,
        binary_width,
        binary_height,
    ));

    variants
}

#[cfg(any(windows, test))]
fn rgba_to_bgra(rgba: &[u8]) -> Vec<u8> {
    let mut out = rgba.to_vec();
    for pixel in out.chunks_exact_mut(4) {
        pixel.swap(0, 2);
        pixel[3] = 255;
    }
    out
}

#[cfg(any(windows, test))]
fn grayscale(rgba: &[u8]) -> Vec<u8> {
    rgba.chunks_exact(4)
        .map(|pixel| {
            (0.299 * f32::from(pixel[0])
                + 0.587 * f32::from(pixel[1])
                + 0.114 * f32::from(pixel[2]))
            .round()
            .clamp(0.0, 255.0) as u8
        })
        .collect()
}

#[cfg(any(windows, test))]
fn stretch(gray: &[u8]) -> Vec<u8> {
    let mut histogram = [0_u32; 256];
    for &value in gray {
        histogram[value as usize] += 1;
    }
    let total = gray.len() as u32;
    let low = percentile(&histogram, total, 0.02);
    let high = percentile(&histogram, total, 0.98);
    if high <= low {
        return gray.to_vec();
    }
    gray.iter()
        .map(|&value| {
            (((f32::from(value) - f32::from(low)) * 255.0 / (f32::from(high) - f32::from(low)))
                .clamp(0.0, 255.0)) as u8
        })
        .collect()
}

#[cfg(any(windows, test))]
fn percentile(histogram: &[u32; 256], total: u32, fraction: f32) -> u8 {
    let target = (total as f32 * fraction) as u32;
    let mut accumulated = 0;
    for (value, &count) in histogram.iter().enumerate() {
        accumulated += count;
        if accumulated >= target {
            return value as u8;
        }
    }
    255
}

/// Mean of a square neighbourhood, for background estimation.
#[cfg(any(windows, test))]
fn box_blur(gray: &[u8], width: u32, height: u32, radius: usize) -> Vec<u8> {
    let (w, h) = (width as usize, height as usize);
    if w == 0 || h == 0 || gray.len() < w * h {
        return Vec::new();
    }
    let mut integral = vec![0_u64; (w + 1) * (h + 1)];
    for y in 0..h {
        let mut row = 0_u64;
        for x in 0..w {
            row += u64::from(gray[y * w + x]);
            integral[(y + 1) * (w + 1) + x + 1] = integral[y * (w + 1) + x + 1] + row;
        }
    }
    let mut out = vec![0_u8; w * h];
    for y in 0..h {
        let top = y.saturating_sub(radius);
        let bottom = (y + radius + 1).min(h);
        for x in 0..w {
            let left = x.saturating_sub(radius);
            let right = (x + radius + 1).min(w);
            let sum = integral[bottom * (w + 1) + right] + integral[top * (w + 1) + left]
                - integral[top * (w + 1) + right]
                - integral[bottom * (w + 1) + left];
            let count = ((right - left) * (bottom - top)) as u64;
            out[y * w + x] = u8::try_from(sum / count).unwrap_or(255);
        }
    }
    out
}

/// Local mean threshold: pixels darker than the mean of their neighbourhood by
/// `offset` become black, the rest white. Handles the sky gradient that a global
/// threshold smears into the text.
#[cfg(any(windows, test))]
fn adaptive_threshold(gray: &[u8], width: u32, height: u32, offset: i32) -> Vec<u8> {
    let (w, h) = (width as usize, height as usize);
    if w == 0 || h == 0 || gray.len() < w * h {
        return Vec::new();
    }

    // Integral image: integral[(y + 1) * (w + 1) + x + 1] is the sum of
    // gray[0..=y][0..=x].
    let mut integral = vec![0_u64; (w + 1) * (h + 1)];
    for y in 0..h {
        let mut row = 0_u64;
        for x in 0..w {
            row += u64::from(gray[y * w + x]);
            integral[(y + 1) * (w + 1) + x + 1] = integral[y * (w + 1) + x + 1] + row;
        }
    }

    let radius = (w.min(h) / 8).max(2);
    let mut out = vec![255_u8; w * h];
    for y in 0..h {
        let top = y.saturating_sub(radius);
        let bottom = (y + radius + 1).min(h);
        for x in 0..w {
            let left = x.saturating_sub(radius);
            let right = (x + radius + 1).min(w);
            let sum = integral[bottom * (w + 1) + right] + integral[top * (w + 1) + left]
                - integral[top * (w + 1) + right]
                - integral[bottom * (w + 1) + left];
            let count = ((right - left) * (bottom - top)) as u64;
            let mean = (sum / count) as i32;
            if i32::from(gray[y * w + x]) + offset < mean {
                out[y * w + x] = 0;
            }
        }
    }
    out
}

/// Score a recognition. Letters and digits count, punctuation costs a point,
/// and Cyrillic text favours an engine whose language is Cyrillic, so the
/// Russian engine beats the English one on Russian HUD labels.
#[cfg(any(windows, test))]
fn score_text(text: &str, language: Option<&str>) -> u32 {
    let cyrillic_engine = language.is_some_and(|tag| {
        let tag = tag.to_ascii_lowercase();
        ["ru", "uk", "be", "bg", "sr", "mk", "kk"]
            .iter()
            .any(|prefix| tag.starts_with(prefix))
    });
    let mut score = 0_i64;
    for ch in text.chars() {
        if ch.is_alphanumeric() {
            score += 2;
            if cyrillic_engine && is_cyrillic(ch) {
                score += 1;
            }
        } else if !ch.is_whitespace() {
            score -= 1;
        }
    }
    u32::try_from(score.max(0)).unwrap_or(u32::MAX)
}

#[cfg(any(windows, test))]
fn is_cyrillic(ch: char) -> bool {
    matches!(ch as u32, 0x0400..=0x04FF)
}

/// The value at `fraction` of the histogram, e.g. 0.98 for the 98th percentile.
#[cfg(any(windows, test))]
fn value_at_percentile(values: &[u8], fraction: f32) -> u8 {
    let mut histogram = [0_u32; 256];
    for &value in values {
        histogram[value as usize] += 1;
    }
    percentile(&histogram, values.len() as u32, fraction)
}

#[cfg(any(windows, test))]
fn invert(gray: &[u8]) -> Vec<u8> {
    gray.iter().map(|value| 255 - value).collect()
}

#[cfg(any(windows, test))]
fn otsu(gray: &[u8]) -> u8 {
    let mut histogram = [0_u32; 256];
    let mut sum = 0.0_f64;
    for &value in gray {
        histogram[value as usize] += 1;
        sum += f64::from(value);
    }
    let mut sum_background = 0.0_f64;
    let mut weight_background = 0_u32;
    let mut best_variance = 0.0_f64;
    let mut threshold = 0_u8;
    for (value, &count) in histogram.iter().enumerate() {
        weight_background += count;
        if weight_background == 0 {
            continue;
        }
        let weight_foreground = gray.len() as u32 - weight_background;
        if weight_foreground == 0 {
            break;
        }
        sum_background += value as f64 * f64::from(count);
        let mean_background = sum_background / f64::from(weight_background);
        let mean_foreground = (sum - sum_background) / f64::from(weight_foreground);
        let between = f64::from(weight_background)
            * f64::from(weight_foreground)
            * (mean_background - mean_foreground).powi(2);
        if between > best_variance {
            best_variance = between;
            threshold = value as u8;
        }
    }
    threshold
}

#[cfg(any(windows, test))]
fn resize_gray(
    gray: &[u8],
    width: u32,
    height: u32,
    factor: u32,
    filter: image::imageops::FilterType,
) -> (Vec<u8>, u32, u32) {
    if factor <= 1 {
        return (gray.to_vec(), width, height);
    }
    let Some(image) = image::GrayImage::from_raw(width, height, gray.to_vec()) else {
        return (gray.to_vec(), width, height);
    };
    let new_width = width.saturating_mul(factor);
    let new_height = height.saturating_mul(factor);
    let resized = image::imageops::resize(&image, new_width, new_height, filter);
    (resized.into_raw(), new_width, new_height)
}

#[cfg(any(windows, test))]
fn upscale_factor(width: u32, height: u32) -> u32 {
    let mut factor = if height <= 80 {
        4
    } else if height <= 160 {
        3
    } else {
        2
    };
    while (width.saturating_mul(factor) > 2400 || height.saturating_mul(factor) > 1600)
        && factor > 1
    {
        factor -= 1;
    }
    factor
}

#[cfg(any(windows, test))]
fn gray_variant(label: &'static str, gray: &[u8], width: u32, height: u32) -> Variant {
    // Windows OCR sees text touching an edge worse than text with a margin, so
    // every variant gets a border in its own background colour.
    let border = gray.first().copied().unwrap_or(255);
    let pad = (height as usize / 12).clamp(4, 32) as u32;
    let padded_width = width + pad * 2;
    let padded_height = height + pad * 2;
    let mut bgra = [border, border, border, 255].repeat((padded_width * padded_height) as usize);
    let source_width = width as usize;
    for row in 0..height as usize {
        for column in 0..source_width {
            let value = gray[row * source_width + column];
            let target = ((row + pad as usize) * padded_width as usize + column + pad as usize) * 4;
            bgra[target..target + 4].copy_from_slice(&[value, value, value, 255]);
        }
    }
    Variant {
        label,
        width: padded_width,
        height: padded_height,
        bgra,
    }
}

#[cfg(windows)]
mod windows_impl {
    use std::path::Path;

    use windows::Globalization::Language;
    use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
    use windows::Media::Ocr::OcrEngine;
    use windows::Storage::Streams::DataWriter;
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
    use windows::core::HSTRING;

    use super::{
        Analysis, Candidate, Frame, OcrError, Preview, Region, Variant, normalize_text, preprocess,
        score_text,
    };

    struct Engine {
        language: Option<String>,
        ocr: OcrEngine,
    }

    pub(super) fn analyze(
        window_title: &str,
        region: Region,
        languages: &[String],
        dump: Option<&Path>,
    ) -> Result<Analysis, OcrError> {
        // OCR is WinRT: the calling thread needs an apartment. Ignoring an
        // already-initialized result is fine.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }

        let frame = capture_frame(window_title, region)?;
        let rgba = frame.rgba;
        let variants = preprocess(&rgba, region.width, region.height);
        if let Some(dir) = dump {
            std::fs::create_dir_all(dir).map_err(|error| OcrError::Preview(error.to_string()))?;
            for (index, variant) in variants.iter().enumerate() {
                let path = dir.join(format!("{index:02}-{}.png", variant.label));
                save_variant(&path, variant)?;
            }
        }

        let engines = create_engines(languages)?;
        let mut candidates = Vec::new();
        let mut last_error = None;
        for engine in &engines {
            for variant in &variants {
                match ocr_variant(&engine.ocr, variant) {
                    Ok(text) => candidates.push(Candidate {
                        language: engine.language.clone(),
                        variant: variant.label.to_string(),
                        score: score_text(&text, engine.language.as_deref()),
                        text,
                    }),
                    Err(error) => last_error = Some(error),
                }
            }
        }

        candidates.sort_by(|a, b| {
            b.score
                .cmp(&a.score)
                .then_with(|| b.text.len().cmp(&a.text.len()))
                .then_with(|| a.variant.cmp(&b.variant))
        });
        candidates.dedup_by(|a, b| a.text == b.text);

        if candidates.is_empty() {
            if let Some(error) = last_error {
                return Err(error);
            }
        }
        let best = candidates.first();
        let preview = Preview {
            region,
            width: region.width,
            height: region.height,
            rgba,
            text: best
                .map(|candidate| candidate.text.clone())
                .unwrap_or_default(),
            language: best.and_then(|candidate| candidate.language.clone()),
            variant: best.map(|candidate| candidate.variant.clone()),
        };
        Ok(Analysis {
            preview,
            candidates,
            variants: variants
                .iter()
                .map(|variant| variant.label.to_string())
                .collect(),
            engines: engines
                .iter()
                .map(|engine| engine.language.clone())
                .collect(),
        })
    }

    /// The whole window as RGBA pixels, no crop.
    pub(super) fn capture_window(window_title: &str) -> Result<Frame, OcrError> {
        let window = find_window(window_title)?;
        let image = window
            .capture_image()
            .map_err(|error| OcrError::Capture(error.to_string()))?;
        let (width, height) = image.dimensions();
        Ok(Frame {
            region: Region {
                x: 0,
                y: 0,
                width,
                height,
            },
            width,
            height,
            window_width: width,
            window_height: height,
            rgba: image.as_raw().clone(),
        })
    }

    /// The largest visible window whose title contains `window_title`.
    fn find_window(window_title: &str) -> Result<xcap::Window, OcrError> {
        let windows = xcap::Window::all().map_err(|error| OcrError::Capture(error.to_string()))?;
        let needle = window_title.trim().to_lowercase();
        let visible: Vec<String> = windows
            .iter()
            .filter(|window| !window.is_minimized().unwrap_or(true))
            .filter_map(|window| window.title().ok())
            .filter(|title| !title.is_empty())
            .take(8)
            .collect();
        windows
            .into_iter()
            .filter(|window| !window.is_minimized().unwrap_or(true))
            .filter(|window| {
                window
                    .title()
                    .map(|title| title.to_lowercase().contains(&needle))
                    .unwrap_or(false)
            })
            .max_by_key(|window| {
                u64::from(window.width().unwrap_or(0)) * u64::from(window.height().unwrap_or(0))
            })
            .ok_or_else(|| {
                OcrError::NoWindow(format!(
                    "{window_title:?}; visible windows: {}",
                    visible.join(", ")
                ))
            })
    }

    /// Find the largest visible window whose title contains `window_title` and
    /// crop `region` out of its pixels as RGBA.
    pub(super) fn capture_frame(window_title: &str, region: Region) -> Result<Frame, OcrError> {
        let frame = capture_window(window_title)?;
        let (full_width, full_height) = (frame.width, frame.height);
        frame
            .crop(region.x, region.y, region.width, region.height)
            .ok_or_else(|| {
                OcrError::Region(format!(
                    "{}x{}+{}+{} outside {}x{}",
                    region.width, region.height, region.x, region.y, full_width, full_height
                ))
            })
    }

    fn save_variant(path: &Path, variant: &Variant) -> Result<(), OcrError> {
        let mut rgba = variant.bgra.clone();
        for pixel in rgba.chunks_exact_mut(4) {
            pixel.swap(0, 2);
        }
        image::save_buffer(
            path,
            &rgba,
            variant.width,
            variant.height,
            image::ColorType::Rgba8,
        )
        .map_err(|error| OcrError::Preview(error.to_string()))
    }

    fn create_engines(languages: &[String]) -> Result<Vec<Engine>, OcrError> {
        let mut engines = Vec::new();
        if !languages.is_empty() {
            for tag in languages {
                let language = Language::CreateLanguage(&HSTRING::from(tag.as_str()))
                    .map_err(|error| OcrError::Ocr(format!("{tag}: {error}")))?;
                let ocr = OcrEngine::TryCreateFromLanguage(&language)
                    .map_err(|error| OcrError::Ocr(format!("{tag}: {error}")))?;
                engines.push(Engine {
                    language: Some(tag.clone()),
                    ocr,
                });
            }
            return Ok(engines);
        }

        for tag in languages_impl()? {
            let Ok(language) = Language::CreateLanguage(&HSTRING::from(tag.as_str())) else {
                continue;
            };
            if let Ok(ocr) = OcrEngine::TryCreateFromLanguage(&language) {
                engines.push(Engine {
                    language: Some(tag),
                    ocr,
                });
            }
        }
        if engines.is_empty() {
            if let Ok(ocr) = OcrEngine::TryCreateFromUserProfileLanguages() {
                engines.push(Engine {
                    language: None,
                    ocr,
                });
            }
        }
        if engines.is_empty() {
            return Err(OcrError::Ocr(
                "no OCR engine; install a Windows OCR language pack".to_string(),
            ));
        }
        Ok(engines)
    }

    fn ocr_variant(engine: &OcrEngine, variant: &Variant) -> Result<String, OcrError> {
        let writer = DataWriter::new().map_err(|error| OcrError::Ocr(error.to_string()))?;
        writer
            .WriteBytes(&variant.bgra)
            .map_err(|error| OcrError::Ocr(error.to_string()))?;
        let buffer = writer
            .DetachBuffer()
            .map_err(|error| OcrError::Ocr(error.to_string()))?;
        let bitmap = SoftwareBitmap::CreateCopyFromBuffer(
            &buffer,
            BitmapPixelFormat::Bgra8,
            variant.width as i32,
            variant.height as i32,
        )
        .map_err(|error| OcrError::Ocr(error.to_string()))?;
        let result = engine
            .RecognizeAsync(&bitmap)
            .map_err(|error| OcrError::Ocr(error.to_string()))?
            .join()
            .map_err(|error| OcrError::Ocr(error.to_string()))?;
        let text = result
            .Text()
            .map_err(|error| OcrError::Ocr(error.to_string()))?
            .to_string();
        Ok(normalize_text(&text))
    }

    pub(super) fn languages() -> Result<Vec<String>, OcrError> {
        languages_impl()
    }

    fn languages_impl() -> Result<Vec<String>, OcrError> {
        let languages = OcrEngine::AvailableRecognizerLanguages()
            .map_err(|error| OcrError::Ocr(error.to_string()))?;
        let count = languages
            .Size()
            .map_err(|error| OcrError::Ocr(error.to_string()))?;
        let mut result = Vec::new();
        for index in 0..count {
            let language = languages
                .GetAt(index)
                .map_err(|error| OcrError::Ocr(error.to_string()))?;
            result.push(
                language
                    .LanguageTag()
                    .map_err(|error| OcrError::Ocr(error.to_string()))?
                    .to_string(),
            );
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regions_parse() {
        assert_eq!(
            Region::parse("10, 20, 300, 40"),
            Some(Region {
                x: 10,
                y: 20,
                width: 300,
                height: 40
            })
        );
        assert!(Region::parse("1,2,3").is_none());
        assert!(Region::parse("1,2,0,4").is_none());
        assert!(Region::parse("1,2,3,4,5").is_none());
        assert!(Region::parse("a,b,c,d").is_none());
    }

    #[test]
    fn text_is_normalised() {
        assert_eq!(normalize_text("  a\r\nb\rc  "), "a\nb\nc");
    }

    #[test]
    fn a_preview_saves_as_png() {
        let dir = std::env::temp_dir().join(format!("wtaid-ocr-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("preview.png");
        let preview = Preview {
            region: Region {
                x: 0,
                y: 0,
                width: 2,
                height: 1,
            },
            width: 2,
            height: 1,
            rgba: vec![255, 0, 0, 255, 0, 255, 0, 255],
            text: "ok".to_string(),
            language: None,
            variant: None,
        };
        preview.save_png(&path).expect("save");
        assert!(path.is_file());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn grayscale_uses_luminance() {
        // red, green, blue
        let rgba = [255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255];
        assert_eq!(grayscale(&rgba), vec![76, 150, 29]);
    }

    #[test]
    fn stretching_uses_the_full_range() {
        let input: Vec<u8> = (0..100).map(|value| 100 + value as u8).collect();
        let output = stretch(&input);
        assert_eq!(output[0], 0);
        assert_eq!(*output.last().expect("non-empty"), 255);
    }

    #[test]
    fn otsu_splits_two_levels() {
        let gray = [0, 0, 0, 255, 255, 255];
        let threshold = otsu(&gray);
        assert!((0..255).contains(&threshold), "threshold {threshold}");
        let binary: Vec<u8> = gray
            .iter()
            .map(|&value| if value > threshold { 255 } else { 0 })
            .collect();
        assert_eq!(binary, vec![0, 0, 0, 255, 255, 255]);
    }

    #[test]
    fn preprocessing_builds_raw_and_enhanced_variants() {
        let width = 8;
        let height = 4;
        let rgba: Vec<u8> = (0..width * height)
            .flat_map(|i| {
                let value = ((i * 37) % 256) as u8;
                [value, value / 2, 255 - value, 255]
            })
            .collect();
        let variants = preprocess(&rgba, width, height);
        assert!(variants.len() >= 4);
        assert_eq!(variants[0].label, "raw");
        assert_eq!(variants[0].width, width);
        assert!(variants.iter().any(|variant| variant.label == "gray"));
        assert!(variants.iter().any(|variant| variant.label == "binary"));
        assert!(variants.iter().any(|variant| variant.label == "adaptive"));
        assert!(variants.iter().any(|variant| variant.label == "shape"));
        assert!(
            variants
                .iter()
                .any(|variant| variant.width > width * upscale_factor(width, height))
        );
    }

    #[test]
    fn box_blur_keeps_a_flat_image_flat() {
        let gray = vec![77_u8; 12 * 5];
        assert_eq!(box_blur(&gray, 12, 5, 3), gray);
    }

    #[test]
    fn shape_threshold_keeps_dark_glyphs() {
        let width = 40_u32;
        let height = 20_u32;
        let mut rgba = Vec::new();
        for y in 0..height {
            for x in 0..width {
                let sky = (120 + x * 2) as u8;
                let value = if (5..10).contains(&x) && (5..15).contains(&y) {
                    sky.saturating_sub(40)
                } else {
                    sky
                };
                rgba.extend_from_slice(&[value, value, value, 255]);
            }
        }
        let variants = preprocess(&rgba, width, height);
        let shape = variants
            .iter()
            .find(|variant| variant.label == "shape")
            .expect("shape variant");
        let darkest = shape
            .bgra
            .chunks_exact(4)
            .map(|pixel| pixel[0])
            .min()
            .expect("pixels");
        let lightest = shape
            .bgra
            .chunks_exact(4)
            .map(|pixel| pixel[0])
            .max()
            .expect("pixels");
        assert!(darkest < 100, "darkest {darkest}");
        assert!(lightest > 200, "lightest {lightest}");
    }

    #[test]
    fn adaptive_threshold_separates_dark_text_from_a_light_sky() {
        let width = 20;
        let height = 10;
        let mut gray = vec![200_u8; width * height];
        // A 2x4 dark block, like one letter.
        for y in 3..7 {
            for x in 5..7 {
                gray[y * width + x] = 60;
            }
        }
        let binary = adaptive_threshold(&gray, width as u32, height as u32, 8);
        assert_eq!(binary.len(), gray.len());
        assert_eq!(binary[3 * width + 5], 0);
        assert_eq!(binary[0], 255);
        // The sky gradient itself must stay white.
        let mut gradient = vec![0_u8; width * height];
        for y in 0..height {
            for x in 0..width {
                gradient[y * width + x] = (100 + x * 4) as u8;
            }
        }
        let binary = adaptive_threshold(&gradient, width as u32, height as u32, 8);
        assert!(binary.iter().all(|&value| value == 255));
    }

    #[test]
    fn scoring_prefers_the_matching_script() {
        let russian = score_text("ЛТЦ БКО 36", Some("ru"));
        let english = score_text("NTU BKO 36", Some("en"));
        assert!(russian > english, "{russian} <= {english}");
        assert_eq!(score_text("a-b", None), 3);
        assert_eq!(score_text("", None), 0);
    }

    #[test]
    fn languages_split_on_commas() {
        assert_eq!(parse_languages("ru-RU, en ,, "), vec!["ru-RU", "en"]);
        assert!(parse_languages("").is_empty());
    }

    #[test]
    fn crop_copies_only_the_requested_rows_and_columns() {
        let frame = Frame {
            region: Region {
                x: 0,
                y: 0,
                width: 4,
                height: 3,
            },
            width: 4,
            height: 3,
            window_width: 4,
            window_height: 3,
            rgba: (0..12)
                .flat_map(|value| [value, value, value, 255])
                .collect(),
        };
        let cropped = frame.crop(1, 1, 2, 2).expect("inside the frame");
        assert_eq!(cropped.width, 2);
        assert_eq!(cropped.height, 2);
        assert_eq!(cropped.region.x, 1);
        assert_eq!(cropped.region.y, 1);
        let first_pixels: Vec<u8> = cropped.rgba.iter().step_by(4).copied().collect();
        assert_eq!(first_pixels, vec![5, 6, 9, 10]);
        assert!(frame.crop(3, 0, 2, 1).is_none());
        assert!(frame.crop(0, 0, 0, 1).is_none());
        assert!(frame.crop(u32::MAX, 0, 1, 1).is_none());
    }

    #[test]
    fn availability_matches_the_platform() {
        assert_eq!(available(), cfg!(windows));
    }
}
