//! Local neural OCR for HUD numbers.
//!
//! This is the alternative to calibrated glyph templates: the [ocrs] engine
//! runs a small text-detection and text-recognition model locally. Nothing is
//! uploaded; the models are plain files the user downloads once.
//!
//! The published recognition model knows Latin letters and digits, not
//! Cyrillic, which is enough for counters: only the digits have to be read.
//! [`NeuralOcr::load`] can restrict the alphabet to digits, so the engine
//! cannot invent letters where a number is expected.
//!
//! [ocrs]: https://github.com/robertknight/ocrs

use std::path::Path;

use ocrs::{ImageSource, OcrEngine, OcrEngineParams, OcrInput};
use rten::Model;
use rten_imageproc::{Point, Rect, RotatedRect};

#[derive(Debug, thiserror::Error)]
pub enum NeuralError {
    #[error("cannot load {path}: {message}")]
    Model { path: String, message: String },
    #[error("bad image: {0}")]
    Image(String),
    #[error("OCR failed: {0}")]
    Ocr(String),
}

/// A loaded OCR engine with its models in memory.
pub struct NeuralOcr {
    engine: OcrEngine,
}

impl NeuralOcr {
    /// Load the detection and recognition models from ONNX files.
    ///
    /// The files are `text-detection.onnx` and `text-recognition.onnx` from the
    /// ocrs model release. With `digits_only` the recogniser can only output
    /// `0-9`, which is what a counter needs.
    ///
    /// # Errors
    ///
    /// [`NeuralError::Model`] when a model cannot be read.
    pub fn load(
        detection: &Path,
        recognition: &Path,
        digits_only: bool,
    ) -> Result<Self, NeuralError> {
        let detection_model = Model::load_file(detection).map_err(|error| NeuralError::Model {
            path: detection.display().to_string(),
            message: error.to_string(),
        })?;
        let recognition_model =
            Model::load_file(recognition).map_err(|error| NeuralError::Model {
                path: recognition.display().to_string(),
                message: error.to_string(),
            })?;
        let engine = OcrEngine::new(OcrEngineParams {
            detection_model: Some(detection_model),
            recognition_model: Some(recognition_model),
            allowed_chars: digits_only.then(|| "0123456789".to_string()),
            ..Default::default()
        })
        .map_err(|error| NeuralError::Ocr(error.to_string()))?;
        Ok(Self { engine })
    }

    /// Load only the recognition model: enough for [`Self::read_boxes`], which
    /// skips the detection stage.
    ///
    /// # Errors
    ///
    /// [`NeuralError::Model`] when the file cannot be read.
    pub fn load_recognition(recognition: &Path, digits_only: bool) -> Result<Self, NeuralError> {
        let recognition_model =
            Model::load_file(recognition).map_err(|error| NeuralError::Model {
                path: recognition.display().to_string(),
                message: error.to_string(),
            })?;
        let engine = OcrEngine::new(OcrEngineParams {
            recognition_model: Some(recognition_model),
            allowed_chars: digits_only.then(|| "0123456789".to_string()),
            ..Default::default()
        })
        .map_err(|error| NeuralError::Ocr(error.to_string()))?;
        Ok(Self { engine })
    }

    /// Recognise the text in an RGBA crop.
    ///
    /// `scale` upscales the crop first; the model was trained on text about
    /// 20-40 pixels tall, so a 14-pixel HUD glyph needs `2`.
    ///
    /// # Errors
    ///
    /// [`NeuralError::Image`] for a bad buffer, [`NeuralError::Ocr`] when the
    /// engine refuses the input.
    pub fn read(
        &self,
        rgba: &[u8],
        width: u32,
        height: u32,
        scale: u32,
    ) -> Result<String, NeuralError> {
        let (input, _) = self.prepare(rgba, width, height, scale)?;
        let text = self
            .engine
            .get_text(&input)
            .map_err(|error| NeuralError::Ocr(error.to_string()))?;
        Ok(text.trim().to_string())
    }

    /// Recognise text inside explicit boxes, skipping the detection model.
    ///
    /// Boxes come from [`wtaid_glyphs::boxes`] or any other segmentation; each
    /// box is recognised as a word. This is much faster than detection and
    /// removes its duplicate boxes, which turn a `36` into `336`.
    ///
    /// # Errors
    ///
    /// [`NeuralError::Image`] for a bad buffer, [`NeuralError::Ocr`] when the
    /// engine refuses the input.
    pub fn read_boxes(
        &self,
        rgba: &[u8],
        width: u32,
        height: u32,
        scale: u32,
        boxes: &[(u32, u32, u32, u32)],
    ) -> Result<String, NeuralError> {
        if boxes.is_empty() {
            return Ok(String::new());
        }
        let (input, scale) = self.prepare(rgba, width, height, scale)?;
        let factor = scale as f32;
        let margin = 1.5 * factor;
        let rects: Vec<RotatedRect> = boxes
            .iter()
            .map(|&(x, y, w, h)| {
                let left = (x as f32 * factor - margin).max(0.0);
                let top = (y as f32 * factor - margin).max(0.0);
                let right = (x + w) as f32 * factor + margin;
                let bottom = (y + h) as f32 * factor + margin;
                RotatedRect::from_rect(Rect::new(
                    Point::from_yx(top, left),
                    Point::from_yx(bottom, right),
                ))
            })
            .collect();
        let recognized = self
            .engine
            .recognize_text(&input, &[rects])
            .map_err(|error| NeuralError::Ocr(error.to_string()))?;
        let mut text = String::new();
        for line in recognized.into_iter().flatten() {
            for character in line.to_string().chars() {
                if !character.is_whitespace() {
                    text.push(character);
                }
            }
        }
        Ok(text)
    }

    fn prepare(
        &self,
        rgba: &[u8],
        width: u32,
        height: u32,
        scale: u32,
    ) -> Result<(OcrInput, u32), NeuralError> {
        if width == 0 || height == 0 || rgba.len() < (width * height * 4) as usize {
            return Err(NeuralError::Image("empty image".to_string()));
        }
        let mut rgb = Vec::with_capacity((width * height * 3) as usize);
        for pixel in rgba.chunks_exact(4) {
            rgb.extend_from_slice(&pixel[..3]);
        }
        let scale = scale.max(1);
        let (scaled_width, scaled_height) = (width * scale, height * scale);
        let pixels = if scale == 1 {
            rgb
        } else {
            let image = image::RgbImage::from_raw(width, height, rgb)
                .ok_or_else(|| NeuralError::Image("invalid RGB buffer".to_string()))?;
            image::imageops::resize(
                &image,
                scaled_width,
                scaled_height,
                image::imageops::FilterType::Lanczos3,
            )
            .into_raw()
        };
        let source = ImageSource::from_bytes(&pixels, (scaled_width, scaled_height))
            .map_err(|error| NeuralError::Image(error.to_string()))?;
        let input = self
            .engine
            .prepare_input(source)
            .map_err(|error| NeuralError::Ocr(error.to_string()))?;
        Ok((input, scale))
    }
}

impl std::fmt::Debug for NeuralOcr {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("NeuralOcr").finish_non_exhaustive()
    }
}
