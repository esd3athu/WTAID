//! Read a HUD region with a local neural OCR model.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use wtaid_glyphs::{CounterTracker, Decoded, Tracked, decode_number};
use wtaid_neural::NeuralOcr;

use crate::glyphs::{Source, load_anchor, load_set};

#[derive(Debug, clap::Args)]
pub struct Args {
    #[command(flatten)]
    source: Source,

    /// Directory with text-detection.onnx and text-recognition.onnx.
    #[arg(long, value_name = "DIR")]
    models: Option<PathBuf>,

    /// Upscale the crop before OCR; HUD glyphs are small.
    #[arg(long, default_value_t = 2)]
    scale: u32,

    /// Find the digits by this label anchor.
    #[arg(long, value_name = "NAME")]
    anchor: Option<String>,

    /// Scale the anchor template for a game window that differs from the
    /// calibration resolution (for example 2.0 for 4K from a 1080p anchor).
    #[arg(long, default_value_t = 1.0)]
    base_scale: f32,

    /// Allow letters and punctuation as well, not only digits.
    #[arg(long)]
    any_text: bool,

    /// Save the crop passed to the model.
    #[arg(long)]
    out: Option<PathBuf>,

    /// Print the boxes handed to the recogniser.
    #[arg(long)]
    verbose: bool,

    /// Find digit boxes with the colour segmenter and recognise each box,
    /// skipping the detection model.
    #[arg(long)]
    segment: bool,

    /// Also read the same crop with this glyph template set and compare.
    #[arg(long, value_name = "NAME")]
    template: Option<String>,

    /// Keep a counter tracker and print the stabilised value.
    #[arg(long)]
    track: bool,

    /// How many captures to read; models stay loaded between them.
    #[arg(long, default_value_t = 1)]
    count: u32,

    /// Delay between captures in milliseconds.
    #[arg(long, default_value_t = 500)]
    interval_ms: u64,
}

pub fn run(args: &Args) -> Result<()> {
    let models = args.models.clone().unwrap_or_else(default_models);
    let context = || {
        format!(
            "loading models from {} (run download-ocr-models.ps1 first)",
            models.display()
        )
    };
    let engine = if args.segment {
        NeuralOcr::load_recognition(&models.join("text-recognition.onnx"), !args.any_text)
            .with_context(context)?
    } else {
        NeuralOcr::load(
            &models.join("text-detection.onnx"),
            &models.join("text-recognition.onnx"),
            !args.any_text,
        )
        .with_context(context)?
    };

    let anchor = args.anchor.as_deref().map(load_anchor).transpose()?;
    let glyphs = args
        .template
        .as_deref()
        .map(|name| load_set(None, name))
        .transpose()?;
    let mut tracker = args.track.then(CounterTracker::new);
    let interval = Duration::from_millis(args.interval_ms.max(50));
    let count = args.count.max(1);
    for index in 0..count {
        if index > 0 {
            std::thread::sleep(interval);
        }
        let search = args.source.frame()?;
        let frame = match &anchor {
            Some(anchor) => {
                let hit = anchor.search_scaled(
                    &search.rgba,
                    search.width,
                    search.height,
                    args.base_scale,
                );
                if hit.score < 0.45 {
                    println!("[{:>2}] label not found (best {:.2})", index + 1, hit.score);
                    continue;
                }
                let rect = anchor.value_rect_at(hit.x, hit.y, hit.scale);
                match search.crop(rect.x, rect.y, rect.width, rect.height) {
                    Some(frame) => frame,
                    None => {
                        println!("[{:>2}] value area outside the region", index + 1);
                        continue;
                    }
                }
            }
            None => search,
        };
        if index == 0 {
            if let Some(path) = &args.out {
                frame.save_png(path)?;
                eprintln!("saved {}", path.display());
            }
        }
        let started = Instant::now();
        let text = if args.segment {
            let found = wtaid_glyphs::boxes(&frame.rgba, frame.width, frame.height);
            if args.verbose {
                eprintln!("boxes: {found:?}");
            }
            let boxes: Vec<(u32, u32, u32, u32)> = found
                .into_iter()
                .map(|rect| (rect.x, rect.y, rect.width, rect.height))
                .collect();
            engine.read_boxes(&frame.rgba, frame.width, frame.height, args.scale, &boxes)?
        } else {
            engine.read(&frame.rgba, frame.width, frame.height, args.scale)?
        };
        let elapsed = started.elapsed().as_millis();

        // A glyph reading on the same crop, when asked for, so the two readers
        // can be compared and only agreed values reach the tracker.
        let glyph_text = glyphs
            .as_ref()
            .and_then(|set| set.read(&frame.rgba, frame.width, frame.height).ok())
            .and_then(|reading| {
                reading
                    .first_line()
                    .map(|line| decode_number(line, tracker.as_ref().and_then(|t| t.previous())))
            })
            .filter(|decoded| !decoded.text.is_empty());

        let fused = fuse(&text, glyph_text.as_ref());
        let outcome = match (&mut tracker, &fused) {
            (Some(tracker), Some(decoded)) => Some(tracker.update(decoded)),
            _ => None,
        };

        if count == 1 {
            println!(
                "{}",
                fused.as_ref().map_or(text.as_str(), |d| d.text.as_str())
            );
            eprintln!(
                "{elapsed} ms, {}x{} at scale {}",
                frame.width, frame.height, args.scale
            );
            if let Some(glyph) = &glyph_text {
                eprintln!("glyphs: {}", glyph.text);
            }
        } else {
            let glyph_part = glyph_text
                .as_ref()
                .map_or_else(String::new, |glyph| format!(" g={}", glyph.text));
            let tracked_part = match outcome {
                Some(Tracked::Accepted { text, .. }) => format!(" -> {text}"),
                Some(Tracked::Rejected { .. }) => {
                    match tracker.as_ref().and_then(CounterTracker::previous) {
                        Some(held) => format!(" -> held {held}"),
                        None => " -> rejected".to_string(),
                    }
                }
                Some(Tracked::NotNumeric { .. }) => " -> not numeric".to_string(),
                None => String::new(),
            };
            println!(
                "[{:>2}] n={:<8}{glyph_part} {elapsed:>4} ms{tracked_part}",
                index + 1,
                text
            );
        }
    }
    Ok(())
}

/// Choose the value the two readers agree on.
///
/// Both non-empty and equal: that value. One empty: the other. They disagree:
/// nothing, so the tracker keeps the previous count instead of guessing.
fn fuse(neural: &str, glyphs: Option<&Decoded>) -> Option<Decoded> {
    let neural = neural.trim();
    match glyphs {
        Some(glyph) if !neural.is_empty() && glyph.text == neural => Some(Decoded {
            text: neural.to_string(),
            value: neural.parse().ok(),
            confidence: 1.0,
        }),
        Some(glyph) if neural.is_empty() => Some(glyph.clone()),
        Some(_) => None,
        None if !neural.is_empty() => Some(Decoded {
            text: neural.to_string(),
            value: neural.parse().ok(),
            confidence: 1.0,
        }),
        None => None,
    }
}

fn default_models() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|directory| directory.join("models")))
        .unwrap_or_else(|| PathBuf::from("models"))
}
