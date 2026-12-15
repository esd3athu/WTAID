//! Glyph templates: calibrate a HUD font once, then read numbers from it.
//!
//! Windows OCR is a general-purpose recogniser, and a 19 px game font with a
//! glow is at the edge of what it can do: counters fill up with bloom, `0` and
//! `8` become indistinguishable, and labels blur into each other. A HUD is a
//! much easier problem than a page of text: the font, size and wording are
//! fixed, and the values are repeated thousands of times.
//!
//! So this crate does not recognise text in general. It stores templates of the
//! glyphs that were calibrated from the game itself, matches each glyph found in
//! a region against them, and decodes the result together with the previous
//! value: a counter that reads `128` and then `120` is far more likely to be
//! `128` misread than a jump of eight.
//!
//! The game draws these glyphs as an outline with a fill, and the scene decides
//! how they look: over a bright sky the fill is darker than the background, over
//! dark terrain it can be brighter, and the panel's opacity changes too. A
//! single threshold therefore turns the digits into outlines in one frame and
//! into solid blobs in the next.
//!
//! Three signals are tried instead: darkness against a blurred copy, colour
//! distance from the blurred background (the HUD colour is a setting, so any hue
//! must work), and brightness for a highlighted panel. Each is cut into a mask, enclosed holes are filled
//! so an outlined digit becomes the same silhouette as a solid one, and the
//! silhouette is matched against the templates by normalised cross-correlation.
//! The signal with the best match wins.
//!
//! ```no_run
//! use wtaid_glyphs::TemplateSet;
//!
//! # fn capture() -> (Vec<u8>, u32, u32) { (Vec::new(), 0, 0) }
//! let (rgba, width, height) = capture();
//! let set = TemplateSet::calibrate("flare", &rgba, width, height, "36").expect("calibrate");
//! let reading = set.read(&rgba, width, height).expect("read");
//! println!("{}", reading.first_line().map(|line| line.raw_text()).unwrap_or_default());
//! ```
//!
//! Calibration is a one-time step per font size: select a region that contains
//! one line of digits, and tell the program what it says. Change the resolution
//! or the HUD scale and calibrate again; the templates are saved as JSON.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

/// Width of the normalised template grid.
pub const GRID_WIDTH: usize = 24;
/// Height of the normalised template grid.
pub const GRID_HEIGHT: usize = 32;
/// Template schema version.
pub const TEMPLATE_VERSION: u32 = 5;
/// Alternates within this score of the best are kept for the decoder.
const ALTERNATIVE_MARGIN: f32 = 0.06;
/// At most this many alternates per glyph.
const MAX_ALTERNATIVES: usize = 3;
/// Below this correlation a glyph is reported as `?`, not as the closest match.
const MIN_SCORE: f32 = 0.3;
/// A component wider than this many glyph widths holds several glyphs.
const SPLIT_RATIO: f32 = 1.45;
/// How many identical low-confidence readings are accepted. A washed-out HUD
/// repeats the same misread for seconds, so the bar is much higher than for a
/// confident change.
const LOW_CONFIDENCE_REPEATS: u32 = 10;
/// Cap on decoded combinations, so a long line cannot explode.
const MAX_COMBINATIONS: usize = 256;

#[derive(Debug, thiserror::Error)]
pub enum GlyphError {
    #[error("no glyphs found in the region")]
    Empty,
    #[error("the region has {found} glyphs but the text has {expected} symbols")]
    Count { found: usize, expected: usize },
    #[error("the region contains {0} lines; select one line")]
    MultipleLines(usize),
    #[error("the text to calibrate must not be empty")]
    EmptyText,
    #[error("template {name:?} is malformed: {reason}")]
    Template { name: String, reason: String },
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
}

/// How much darker than its surroundings each pixel is.
///
/// `0` is background, `255` is a pixel far darker than the blurred copy of the
/// region. Subtracting the blurred copy is what removes the sky gradient and
/// most of the glow, whose spatial scale is much larger than a glyph.
#[derive(Debug, Clone, PartialEq)]
pub struct Ink {
    width: u32,
    height: u32,
    values: Vec<u8>,
    /// Share of the 98th percentile used as the segmentation cut.
    fraction: f32,
}

impl Ink {
    /// Frame width.
    #[must_use]
    pub fn width(&self) -> u32 {
        self.width
    }

    /// Frame height.
    #[must_use]
    pub fn height(&self) -> u32 {
        self.height
    }

    /// Contrast at a pixel.
    #[must_use]
    pub fn value(&self, x: u32, y: u32) -> u8 {
        self.values[(y * self.width + x) as usize]
    }

    /// Whether the pixel is meaningfully darker than the background.
    #[must_use]
    pub fn ink(&self, x: u32, y: u32) -> bool {
        self.value(x, y) != 0
    }

    /// The contrast map as RGBA, dark where the glyphs are, for debug dumps.
    #[must_use]
    pub fn to_rgba(&self) -> Vec<u8> {
        let mut rgba = Vec::with_capacity(self.values.len() * 4);
        for &value in &self.values {
            let level = 255 - value;
            rgba.extend_from_slice(&[level, level, level, 255]);
        }
        rgba
    }
}

/// A rectangle inside the captured region.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    /// Left edge.
    pub x: u32,
    /// Top edge.
    pub y: u32,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
}

/// One calibrated character, stored as a normalised contrast bitmap.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Template {
    /// The character the bitmap shows.
    pub ch: char,
    /// [`GRID_WIDTH`] × [`GRID_HEIGHT`] contrast values, row-major.
    pub cells: Vec<u8>,
}

/// A calibrated font: templates for the characters of one HUD text style.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TemplateSet {
    /// Schema version.
    pub version: u32,
    /// Human-readable name, e.g. `flare`.
    pub name: String,
    /// Average glyph width in the source region, in pixels.
    pub glyph_width: f32,
    /// Average glyph height in the source region, in pixels.
    pub glyph_height: f32,
    /// Direction of the HUD colour against its background, learned at
    /// calibration. The projection onto it separates the glyphs from scenery of
    /// any other colour.
    pub direction: [f32; 3],
    /// Character templates.
    pub templates: Vec<Template>,
}

/// A glyph found in the region, with its best match and close alternatives.
#[derive(Debug, Clone, PartialEq)]
pub struct GlyphMatch {
    /// Best match.
    pub ch: char,
    /// Correlation in `0..=1`; `1` is identical to the template.
    pub score: f32,
    /// Other characters within [`ALTERNATIVE_MARGIN`] of the best, best first.
    pub alternatives: Vec<(char, f32)>,
    /// Where the glyph was found.
    pub rect: Rect,
}

/// One recognised line.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    /// Glyphs, left to right.
    pub glyphs: Vec<GlyphMatch>,
}

impl Line {
    /// The best characters, without spaces.
    #[must_use]
    pub fn raw_text(&self) -> String {
        self.glyphs.iter().map(|glyph| glyph.ch).collect()
    }

    /// The best characters with a space wherever the gap between glyphs is
    /// wider than half the line height.
    #[must_use]
    pub fn text(&self) -> String {
        let mut text = String::new();
        let height = self
            .glyphs
            .iter()
            .map(|glyph| glyph.rect.height)
            .max()
            .unwrap_or(0)
            .max(1);
        let mut previous_end = None;
        for glyph in &self.glyphs {
            if let Some(end) = previous_end {
                if glyph.rect.x > end && glyph.rect.x - end > height / 2 {
                    text.push(' ');
                }
            }
            text.push(glyph.ch);
            previous_end = Some(glyph.rect.x + glyph.rect.width);
        }
        text
    }

    /// Average score of the chosen glyphs.
    #[must_use]
    pub fn confidence(&self) -> f32 {
        if self.glyphs.is_empty() {
            return 0.0;
        }
        let total: f32 = self.glyphs.iter().map(|glyph| glyph.score).sum();
        total / self.glyphs.len() as f32
    }
}

/// The result of one capture.
#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
    /// Lines, top to bottom.
    pub lines: Vec<Line>,
}

impl Reading {
    /// The first line, if any.
    #[must_use]
    pub fn first_line(&self) -> Option<&Line> {
        self.lines.first()
    }

    /// Every line joined with `\n`.
    #[must_use]
    pub fn text(&self) -> String {
        self.lines
            .iter()
            .map(Line::text)
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// A string decoded from a line, with the numeric value when it is all digits.
#[derive(Debug, Clone, PartialEq)]
pub struct Decoded {
    /// The chosen characters.
    pub text: String,
    /// Parsed value when `text` is all ASCII digits.
    pub value: Option<i64>,
    /// Mean score of the chosen glyphs.
    pub confidence: f32,
}

/// What the tracker did with a reading.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Tracked {
    /// The reading was accepted; `changed` is false when it repeats the last.
    Accepted {
        /// Accepted text.
        text: String,
        /// Whether it differs from the previous value.
        changed: bool,
    },
    /// The reading looked impossible and was ignored.
    Rejected {
        /// Ignored text.
        text: String,
    },
    /// The reading is not a number, so the tracker passes it through.
    NotNumeric {
        /// Passed text.
        text: String,
    },
}

/// Rejects implausible jumps in a counter.
///
/// Counters only fall (flares, chaff, ammo, fuel), so a rise is rejected until
/// it repeats [`Self::repeats_before_accept`] times, which covers rearming
/// without a restart. Drops are accepted, because spamming countermeasures can
/// burn several in one frame.
#[derive(Debug, Clone)]
pub struct CounterTracker {
    previous: Option<i64>,
    previous_len: Option<usize>,
    max_rise: i64,
    max_drop: i64,
    min_score: f32,
    pending: Option<(String, u32)>,
    repeats: u32,
}

impl CounterTracker {
    /// A tracker that rejects any rise.
    #[must_use]
    pub fn new() -> Self {
        Self::allow_rise(0)
    }

    /// A tracker that accepts rises up to `max_rise`, e.g. after a rearm.
    #[must_use]
    pub fn allow_rise(max_rise: i64) -> Self {
        Self {
            previous: None,
            previous_len: None,
            max_rise,
            max_drop: 3,
            min_score: 0.75,
            pending: None,
            repeats: 3,
        }
    }

    /// How many identical rejected readings are accepted anyway.
    #[must_use]
    pub fn repeats_before_accept(&self) -> u32 {
        self.repeats
    }

    /// A change below this score is not trusted until it repeats.
    #[must_use]
    pub fn min_score(&self) -> f32 {
        self.min_score
    }

    /// The largest drop accepted without repeating, e.g. a burst of flares.
    #[must_use]
    pub fn max_drop(&self) -> i64 {
        self.max_drop
    }

    /// Set how far a value may fall in one frame before it must repeat.
    #[must_use]
    pub fn with_max_drop(mut self, max_drop: i64) -> Self {
        self.max_drop = max_drop.max(0);
        self
    }

    /// Set the score below which a change needs to repeat.
    #[must_use]
    pub fn with_min_score(mut self, min_score: f32) -> Self {
        self.min_score = min_score.clamp(0.0, 1.0);
        self
    }

    /// The last accepted value.
    #[must_use]
    pub fn previous(&self) -> Option<i64> {
        self.previous
    }

    /// Feed a decoded reading.
    pub fn update(&mut self, decoded: &Decoded) -> Tracked {
        let Some(value) = decoded.value else {
            return Tracked::NotNumeric {
                text: decoded.text.clone(),
            };
        };
        if self.previous == Some(value) {
            self.pending = None;
            return Tracked::Accepted {
                text: decoded.text.clone(),
                changed: false,
            };
        }
        let digits = decoded.text.chars().count();
        let accepted = self.previous.is_none_or(|previous| {
            value >= previous - self.max_drop && value <= previous + self.max_rise
        }) && decoded.confidence >= self.min_score
            && self.previous_len.is_none_or(|length| length == digits);
        if accepted {
            self.previous = Some(value);
            self.previous_len = Some(digits);
            self.pending = None;
            return Tracked::Accepted {
                text: decoded.text.clone(),
                changed: true,
            };
        }
        match &mut self.pending {
            Some((text, count)) if *text == decoded.text => *count += 1,
            _ => self.pending = Some((decoded.text.clone(), 1)),
        }
        let count = self.pending.as_ref().map_or(0, |(_, count)| *count);
        let needed = if decoded.confidence >= self.min_score {
            self.repeats
        } else {
            LOW_CONFIDENCE_REPEATS
        };
        if count >= needed {
            self.previous = Some(value);
            self.previous_len = Some(digits);
            self.pending = None;
            return Tracked::Accepted {
                text: decoded.text.clone(),
                changed: true,
            };
        }
        Tracked::Rejected {
            text: decoded.text.clone(),
        }
    }
}

impl Default for CounterTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl TemplateSet {
    /// Build templates by cutting the glyphs out of a region.
    ///
    /// `text` is what the region says; whitespace is ignored and every other
    /// symbol must line up with one glyph. The region must contain exactly one
    /// line.
    ///
    /// # Errors
    ///
    /// [`GlyphError::Empty`], [`GlyphError::EmptyText`],
    /// [`GlyphError::MultipleLines`] or [`GlyphError::Count`].
    pub fn calibrate(
        name: &str,
        rgba: &[u8],
        width: u32,
        height: u32,
        text: &str,
    ) -> Result<Self, GlyphError> {
        let symbols: Vec<char> = text.chars().filter(|ch| !ch.is_whitespace()).collect();
        if symbols.is_empty() {
            return Err(GlyphError::EmptyText);
        }
        let diffs = color_difference(rgba, width, height, ((height / 2).max(6)) as usize);
        let guess = estimate_direction(&diffs, 0.01);
        let mut chosen = None;
        let mut best_count = 0;
        for ink in [
            prepare(rgba, width, height),
            prepare_blue(rgba, width, height),
            prepare_color(rgba, width, height),
            prepare_bright(rgba, width, height),
            prepare_projection(rgba, width, height, guess),
        ] {
            let segmented = segment(&ink, None, None);
            if !plausible(&segmented.rects) {
                continue;
            }
            best_count = best_count.max(segmented.rects.len());
            if segmented.rects.len() == symbols.len() {
                chosen = Some((ink, segmented));
                break;
            }
        }
        if best_count == 0 {
            return Err(GlyphError::Empty);
        }
        let Some((ink, segmented)) = chosen else {
            return Err(GlyphError::Count {
                found: best_count,
                expected: symbols.len(),
            });
        };
        let lines = group_lines(&segmented.rects);
        if lines.len() > 1 {
            return Err(GlyphError::MultipleLines(lines.len()));
        }
        let rects = &lines[0];
        if rects.len() != symbols.len() {
            return Err(GlyphError::Count {
                found: rects.len(),
                expected: symbols.len(),
            });
        }
        let glyph_width =
            rects.iter().map(|rect| rect.width).sum::<u32>() as f32 / rects.len() as f32;
        let glyph_height =
            rects.iter().map(|rect| rect.height).sum::<u32>() as f32 / rects.len() as f32;
        let direction = direction_from_mask(&diffs, &segmented.mask);
        let templates = symbols
            .into_iter()
            .zip(rects)
            .map(|(ch, rect)| Template {
                ch,
                cells: normalise_mask(&segmented.mask, ink.width, ink.height, *rect),
            })
            .collect();
        Ok(Self {
            version: TEMPLATE_VERSION,
            name: name.to_string(),
            glyph_width,
            glyph_height,
            direction,
            templates,
        })
    }

    /// Load a template set from JSON.
    ///
    /// # Errors
    ///
    /// [`GlyphError::Io`], [`GlyphError::Json`] or [`GlyphError::Template`] when
    /// the grid size does not match this build.
    pub fn load(path: &Path) -> Result<Self, GlyphError> {
        let text = std::fs::read_to_string(path)?;
        let set: Self = serde_json::from_str(&text)?;
        set.validate()?;
        Ok(set)
    }

    /// Save the set as pretty JSON.
    ///
    /// # Errors
    ///
    /// [`GlyphError::Io`] or [`GlyphError::Json`].
    pub fn save(&self, path: &Path) -> Result<(), GlyphError> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let text = serde_json::to_string_pretty(self)?;
        std::fs::write(path, text)?;
        Ok(())
    }

    /// Add the templates of another set, replacing glyphs of the same
    /// character and keeping the rest.
    pub fn merge(&mut self, other: &Self) {
        for template in &other.templates {
            self.templates.retain(|existing| existing.ch != template.ch);
            self.templates.push(template.clone());
        }
    }

    /// Check that every template has the expected shape.
    ///
    /// # Errors
    ///
    /// [`GlyphError::Template`] with the character and the reason.
    pub fn validate(&self) -> Result<(), GlyphError> {
        if self.version != TEMPLATE_VERSION {
            return Err(GlyphError::Template {
                name: self.name.clone(),
                reason: format!(
                    "schema {}, expected {TEMPLATE_VERSION}; recalibrate",
                    self.version
                ),
            });
        }
        if !self.glyph_width.is_finite() || self.glyph_width <= 0.0 {
            return Err(GlyphError::Template {
                name: self.name.clone(),
                reason: format!("glyph width {} is not positive", self.glyph_width),
            });
        }
        for template in &self.templates {
            if template.cells.len() != GRID_WIDTH * GRID_HEIGHT {
                return Err(GlyphError::Template {
                    name: template.ch.to_string(),
                    reason: format!(
                        "{} cells, expected {}",
                        template.cells.len(),
                        GRID_WIDTH * GRID_HEIGHT
                    ),
                });
            }
        }
        if self.templates.is_empty() {
            return Err(GlyphError::Template {
                name: self.name.clone(),
                reason: "no templates".to_string(),
            });
        }
        Ok(())
    }

    /// Characters this set knows.
    #[must_use]
    pub fn characters(&self) -> Vec<char> {
        let mut chars: Vec<char> = self.templates.iter().map(|template| template.ch).collect();
        chars.sort_unstable();
        chars.dedup();
        chars
    }

    /// Recognise every glyph in a captured region.
    ///
    /// # Errors
    ///
    /// [`GlyphError::Template`] if the set is empty, [`GlyphError::Empty`] when
    /// the region has no glyphs.
    pub fn read(&self, rgba: &[u8], width: u32, height: u32) -> Result<Reading, GlyphError> {
        self.validate()?;
        // Try both signals: the luminance map loses a blue glyph over dark
        // terrain, the chroma map loses a grey one. The better reading wins.
        let mut best: Option<Reading> = None;
        for ink in [
            prepare(rgba, width, height),
            prepare_blue(rgba, width, height),
            prepare_color(rgba, width, height),
            prepare_bright(rgba, width, height),
            prepare_projection(rgba, width, height, self.direction),
        ] {
            let Some(reading) = self.read_with(&ink) else {
                continue;
            };
            if best
                .as_ref()
                .is_none_or(|current| quality(&reading) > quality(current))
            {
                best = Some(reading);
            }
        }
        best.ok_or(GlyphError::Empty)
    }

    fn read_with(&self, ink: &Ink) -> Option<Reading> {
        let segmented = segment(ink, Some(self.glyph_height), Some(self.glyph_width));
        if segmented.rects.is_empty() {
            return None;
        }
        let lines = group_lines(&segmented.rects)
            .into_iter()
            .map(|line| Line {
                glyphs: line
                    .into_iter()
                    .map(|rect| self.match_cells(&segmented.mask, ink.width, ink.height, rect))
                    .collect(),
            })
            .collect();
        Some(Reading { lines })
    }

    fn match_cells(&self, mask: &[bool], width: u32, height: u32, rect: Rect) -> GlyphMatch {
        let cells = normalise_mask(mask, width, height, rect);
        let mut scores: BTreeMap<char, f32> = BTreeMap::new();
        for template in &self.templates {
            let score = similarity(&cells, &template.cells);
            let entry = scores.entry(template.ch).or_insert(score);
            if score > *entry {
                *entry = score;
            }
        }
        let mut ranked: Vec<(char, f32)> = scores.into_iter().collect();
        ranked.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        let (ch, score) = ranked.first().copied().unwrap_or(('?', 0.0));
        if score < MIN_SCORE {
            return GlyphMatch {
                ch: '?',
                score: score.max(0.0),
                alternatives: Vec::new(),
                rect,
            };
        }
        let alternatives = ranked
            .iter()
            .skip(1)
            .take_while(|(_, other)| score - other <= ALTERNATIVE_MARGIN)
            .take(MAX_ALTERNATIVES)
            .copied()
            .collect();
        GlyphMatch {
            ch,
            score,
            alternatives,
            rect,
        }
    }
}

/// Decode a line as a number, preferring the value closest to `previous`.
///
/// The best template match is not always right: `0` and `8` are nearly
/// identical when bloom fills the counters. When the glyph's alternatives are
/// close, the previous value breaks the tie: a counter at `128` reading `8` as
/// either `8` or `0` becomes `128`, not `120`.
#[must_use]
pub fn decode_number(line: &Line, previous: Option<i64>) -> Decoded {
    if line.glyphs.is_empty() {
        return Decoded {
            text: String::new(),
            value: None,
            confidence: 0.0,
        };
    }
    let mut options: Vec<Vec<(char, f32)>> = Vec::with_capacity(line.glyphs.len());
    for glyph in &line.glyphs {
        let mut candidates = vec![(glyph.ch, glyph.score)];
        candidates.extend(glyph.alternatives.iter().copied());
        options.push(candidates);
    }

    let mut combinations: Vec<(String, f32, usize)> = vec![(String::new(), 0.0, 0)];
    for glyph_options in &options {
        let mut next = Vec::new();
        for (prefix, cost, count) in &combinations {
            for (ch, score) in glyph_options {
                if next.len() >= MAX_COMBINATIONS {
                    break;
                }
                next.push((format!("{prefix}{ch}"), cost + (1.0 - score), count + 1));
            }
        }
        combinations = next;
        if combinations.is_empty() {
            break;
        }
    }

    let mut best: Option<(String, f32, f32, usize, Option<i64>)> = None;
    for (text, match_cost, count) in combinations {
        let value = text.parse::<i64>().ok();
        let continuity = match (value, previous) {
            (Some(value), Some(previous)) => continuity_cost(value, previous),
            _ => 0.0,
        };
        if best
            .as_ref()
            .is_none_or(|(_, best_match, best_continuity, _, _)| {
                match_cost + continuity < best_match + best_continuity
            })
        {
            best = Some((text, match_cost, continuity, count, value));
        }
    }

    match best {
        Some((text, match_cost, _, count, value)) => {
            let mean_score = if count == 0 {
                0.0
            } else {
                1.0 - match_cost / count as f32
            };
            Decoded {
                text,
                value,
                confidence: mean_score.clamp(0.0, 1.0),
            }
        }
        None => Decoded {
            text: String::new(),
            value: None,
            confidence: 0.0,
        },
    }
}

/// Extra cost for a value that moved away from the previous one.
fn continuity_cost(value: i64, previous: i64) -> f32 {
    let delta = value - previous;
    if delta == 0 {
        0.0
    } else if delta < 0 {
        // A drop of a few is normal when countermeasures are spammed; a drop of
        // dozens in one frame is more likely a misread.
        0.06 * ((-delta) as f32).min(15.0)
    } else {
        0.5 + 0.1 * (delta as f32).min(20.0)
    }
}

/// Turn RGBA pixels into a contrast map.
///
/// A pixel's value is how much darker it is than a blurred copy of the region.
/// The blur removes the sky gradient and most of the glow, because both change
/// slowly compared with a glyph; what is left is the glyph itself, whether the
/// game draws it solid or as an outline.
#[must_use]
pub fn prepare(rgba: &[u8], width: u32, height: u32) -> Ink {
    let (w, h) = (width as usize, height as usize);
    let mut ink = Ink {
        width,
        height,
        values: vec![0; w.saturating_mul(h)],
        fraction: 0.12,
    };
    if w == 0 || h == 0 || rgba.len() < w * h * 4 {
        return ink;
    }
    let gray: Vec<u8> = rgba
        .chunks_exact(4)
        .map(|pixel| {
            (0.299 * f32::from(pixel[0])
                + 0.587 * f32::from(pixel[1])
                + 0.114 * f32::from(pixel[2]))
            .round()
            .clamp(0.0, 255.0) as u8
        })
        .collect();
    let radius = ((height / 2).max(6)) as usize;
    let background = box_blur(&gray, w, h, radius);
    for ((value, &background), &pixel) in ink.values.iter_mut().zip(&background).zip(&gray) {
        *value = background.saturating_sub(pixel);
    }
    ink
}

/// How far a pixel's colour is from the blurred colour behind it.
///
/// The HUD colour is a setting: cyan, red, green, white, anything. Instead of
/// assuming one hue, compare each channel with the blurred copy of that channel
/// and keep the largest difference. A coloured glyph over a grey or brown
/// landscape then stands out even when its luminance matches the scenery, and a
/// white glyph stands out through the same numbers.
#[must_use]
pub fn prepare_color(rgba: &[u8], width: u32, height: u32) -> Ink {
    color_ink(rgba, width, height, ((height / 2).max(6)) as usize)
}

fn color_ink(rgba: &[u8], width: u32, height: u32, radius: usize) -> Ink {
    let (w, h) = (width as usize, height as usize);
    let mut ink = Ink {
        width,
        height,
        values: vec![0; w.saturating_mul(h)],
        fraction: 0.3,
    };
    if w == 0 || h == 0 || rgba.len() < w * h * 4 {
        return ink;
    }
    let mut channels = [vec![0_u8; w * h], vec![0_u8; w * h], vec![0_u8; w * h]];
    for (index, pixel) in rgba.chunks_exact(4).enumerate() {
        channels[0][index] = pixel[0];
        channels[1][index] = pixel[1];
        channels[2][index] = pixel[2];
    }
    let blurred: Vec<Vec<u8>> = channels
        .iter()
        .map(|channel| box_blur(channel, w, h, radius))
        .collect();
    for (index, value) in ink.values.iter_mut().enumerate() {
        let mut best = 0_u8;
        for channel in 0..3 {
            let difference = (i32::from(channels[channel][index])
                - i32::from(blurred[channel][index]))
            .unsigned_abs();
            best = best.max(u8::try_from(difference).unwrap_or(255));
        }
        *value = best;
    }
    ink
}

/// How much bluer a pixel is than its red and green channels.
///
/// A cyan HUD is common and a red reticle crossing the panel has none of this
/// difference, so this signal stays clean when the generic one picks up the
/// reticle. Other hues are covered by [`prepare_color`].
#[must_use]
pub fn prepare_blue(rgba: &[u8], width: u32, height: u32) -> Ink {
    let (w, h) = (width as usize, height as usize);
    let mut ink = Ink {
        width,
        height,
        values: vec![0; w.saturating_mul(h)],
        fraction: 0.4,
    };
    if w == 0 || h == 0 || rgba.len() < w * h * 4 {
        return ink;
    }
    for (value, pixel) in ink.values.iter_mut().zip(rgba.chunks_exact(4)) {
        let blue = u16::from(pixel[2]);
        let rest = u16::from(pixel[0].max(pixel[1]));
        *value = u8::try_from(blue.saturating_sub(rest)).unwrap_or(255);
    }
    ink
}

/// Per-pixel colour difference from a blurred copy of each channel.
fn color_difference(rgba: &[u8], width: u32, height: u32, radius: usize) -> Vec<[f32; 3]> {
    let (w, h) = (width as usize, height as usize);
    if w == 0 || h == 0 || rgba.len() < w * h * 4 {
        return Vec::new();
    }
    let mut channels = [vec![0_u16; w * h], vec![0_u16; w * h], vec![0_u16; w * h]];
    for (index, pixel) in rgba.chunks_exact(4).enumerate() {
        channels[0][index] = u16::from(pixel[0]);
        channels[1][index] = u16::from(pixel[1]);
        channels[2][index] = u16::from(pixel[2]);
    }
    let blurred: Vec<Vec<u8>> = channels
        .iter()
        .map(|channel| {
            let bytes: Vec<u8> = channel.iter().map(|&value| value as u8).collect();
            box_blur(&bytes, w, h, radius)
        })
        .collect();
    (0..w * h)
        .map(|index| {
            [
                f32::from(channels[0][index]) - f32::from(blurred[0][index]),
                f32::from(channels[1][index]) - f32::from(blurred[1][index]),
                f32::from(channels[2][index]) - f32::from(blurred[2][index]),
            ]
        })
        .collect()
}

/// Project the colour difference onto a learned direction.
///
/// The HUD colour is uniform, the scenery is not: projecting onto the direction
/// the glyphs differ from their background keeps red glyphs over green fields
/// and blue glyphs over brown ones, where the plain colour distance would be
/// swamped by the scenery's own colours.
fn projection_ink(rgba: &[u8], width: u32, height: u32, direction: [f32; 3], radius: usize) -> Ink {
    let mut ink = Ink {
        width,
        height,
        values: vec![0; (width as usize).saturating_mul(height as usize)],
        fraction: 0.3,
    };
    let differences = color_difference(rgba, width, height, radius);
    for (value, difference) in ink.values.iter_mut().zip(differences) {
        let projection = difference[0] * direction[0]
            + difference[1] * direction[1]
            + difference[2] * direction[2];
        *value = projection.clamp(0.0, 255.0) as u8;
    }
    ink
}

/// A colour direction for [`projection_ink`].
#[must_use]
pub fn prepare_projection(rgba: &[u8], width: u32, height: u32, direction: [f32; 3]) -> Ink {
    projection_ink(
        rgba,
        width,
        height,
        direction,
        ((height / 2).max(6)) as usize,
    )
}

fn normalise_direction(vector: [f32; 3]) -> [f32; 3] {
    let norm = (vector[0] * vector[0] + vector[1] * vector[1] + vector[2] * vector[2]).sqrt();
    if norm <= f32::EPSILON {
        [0.299, 0.587, 0.114]
    } else {
        [vector[0] / norm, vector[1] / norm, vector[2] / norm]
    }
}

/// Learn the direction from the strongest colour differences in a frame.
fn estimate_direction(differences: &[[f32; 3]], fraction: f32) -> [f32; 3] {
    if differences.is_empty() {
        return [0.299, 0.587, 0.114];
    }
    let mut magnitudes: Vec<f32> = differences
        .iter()
        .map(|difference| {
            difference[0]
                .abs()
                .max(difference[1].abs())
                .max(difference[2].abs())
        })
        .collect();
    magnitudes.sort_by(f32::total_cmp);
    let cut = magnitudes[(magnitudes.len() as f32 * (1.0 - fraction)) as usize];
    let mut mean = [0.0_f32; 3];
    let mut count = 0.0_f32;
    for difference in differences {
        if difference[0]
            .abs()
            .max(difference[1].abs())
            .max(difference[2].abs())
            >= cut
        {
            for channel in 0..3 {
                mean[channel] += difference[channel];
            }
            count += 1.0;
        }
    }
    if count == 0.0 {
        return [0.299, 0.587, 0.114];
    }
    normalise_direction([mean[0] / count, mean[1] / count, mean[2] / count])
}

/// Learn the direction from the pixels a segmentation called glyphs.
fn direction_from_mask(differences: &[[f32; 3]], mask: &[bool]) -> [f32; 3] {
    let mut mean = [0.0_f32; 3];
    let mut count = 0.0_f32;
    for (difference, &inside) in differences.iter().zip(mask) {
        if inside {
            for channel in 0..3 {
                mean[channel] += difference[channel];
            }
            count += 1.0;
        }
    }
    if count == 0.0 {
        return [0.299, 0.587, 0.114];
    }
    normalise_direction([mean[0] / count, mean[1] / count, mean[2] / count])
}

/// The same as [`prepare`], but for glyphs drawn brighter than the background,
/// as a highlighted panel sometimes does.
#[must_use]
pub fn prepare_bright(rgba: &[u8], width: u32, height: u32) -> Ink {
    let (w, h) = (width as usize, height as usize);
    let mut ink = Ink {
        width,
        height,
        values: vec![0; w.saturating_mul(h)],
        fraction: 0.12,
    };
    if w == 0 || h == 0 || rgba.len() < w * h * 4 {
        return ink;
    }
    let gray: Vec<u8> = rgba
        .chunks_exact(4)
        .map(|pixel| {
            (0.299 * f32::from(pixel[0])
                + 0.587 * f32::from(pixel[1])
                + 0.114 * f32::from(pixel[2]))
            .round()
            .clamp(0.0, 255.0) as u8
        })
        .collect();
    let radius = ((height / 2).max(6)) as usize;
    let background = box_blur(&gray, w, h, radius);
    for ((value, &background), &pixel) in ink.values.iter_mut().zip(&background).zip(&gray) {
        *value = pixel.saturating_sub(background);
    }
    ink
}

fn box_blur(gray: &[u8], width: usize, height: usize, radius: usize) -> Vec<u8> {
    let mut integral = vec![0_u64; (width + 1) * (height + 1)];
    for y in 0..height {
        let mut row = 0_u64;
        for x in 0..width {
            row += u64::from(gray[y * width + x]);
            integral[(y + 1) * (width + 1) + x + 1] = integral[y * (width + 1) + x + 1] + row;
        }
    }
    let mut out = vec![0_u8; width * height];
    for y in 0..height {
        let top = y.saturating_sub(radius);
        let bottom = (y + radius + 1).min(height);
        for x in 0..width {
            let left = x.saturating_sub(radius);
            let right = (x + radius + 1).min(width);
            let sum = integral[bottom * (width + 1) + right] + integral[top * (width + 1) + left]
                - integral[top * (width + 1) + right]
                - integral[bottom * (width + 1) + left];
            let count = ((right - left) * (bottom - top)) as u64;
            out[y * width + x] = u8::try_from(sum / count).unwrap_or(255);
        }
    }
    out
}

fn percentile(values: &[u8], fraction: f32) -> u8 {
    let mut histogram = [0_u32; 256];
    for &value in values {
        histogram[value as usize] += 1;
    }
    let target = (values.len() as f32 * fraction) as u32;
    let mut accumulated = 0;
    for (value, &count) in histogram.iter().enumerate() {
        accumulated += count;
        if accumulated >= target.max(1) {
            return value as u8;
        }
    }
    255
}

fn quality(reading: &Reading) -> f32 {
    let glyphs: Vec<&GlyphMatch> = reading.lines.iter().flat_map(|line| &line.glyphs).collect();
    if glyphs.is_empty() {
        return 0.0;
    }
    let score: f32 = glyphs.iter().map(|glyph| glyph.score).sum();
    let unknown = glyphs.iter().filter(|glyph| glyph.ch == '?').count();
    score / glyphs.len() as f32 - 0.2 * unknown as f32
}

/// Join pieces of one glyph that a faded fill tore apart.
///
/// Fragments of the same glyph overlap each other's boxes; neighbouring digits
/// do not, so overlapping boxes are unioned until nothing changes.
fn merge_overlapping(rects: Vec<Rect>) -> Vec<Rect> {
    let mut rects = rects;
    loop {
        let mut merged = false;
        'outer: for first in 0..rects.len() {
            for second in first + 1..rects.len() {
                let a = rects[first];
                let b = rects[second];
                if overlaps(a, b) {
                    let left = a.x.min(b.x);
                    let top = a.y.min(b.y);
                    let right = (a.x + a.width).max(b.x + b.width);
                    let bottom = (a.y + a.height).max(b.y + b.height);
                    rects[first] = Rect {
                        x: left,
                        y: top,
                        width: right - left,
                        height: bottom - top,
                    };
                    rects.remove(second);
                    merged = true;
                    break 'outer;
                }
            }
        }
        if !merged {
            return rects;
        }
    }
}

fn overlaps(a: Rect, b: Rect) -> bool {
    a.x < b.x + b.width && b.x < a.x + a.width && a.y < b.y + b.height && b.y < a.y + a.height
}

/// Drop boxes that cannot be glyphs: fragments far smaller than the font, and
/// tall elements such as a panel border.
fn filter_height(rects: Vec<Rect>, expected: f32) -> Vec<Rect> {
    let expected = expected.max(1.0);
    rects
        .into_iter()
        .filter(|rect| {
            let height = rect.height as f32;
            height >= expected * 0.55 && height <= expected * 1.35
        })
        .collect()
}

/// A segmentation result: the filled glyph mask and the glyph boxes.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Segmented {
    mask: Vec<bool>,
    rects: Vec<Rect>,
}

/// Cut the signal into a binary mask.
///
/// The cut is deliberately lenient: it only has to find where a glyph is, not
/// decide which pixels belong to it. A tight cut would turn an outlined digit
/// into loose fragments; a lenient one keeps it whole, and glyphs that the glow
/// welds together are split later by width.
fn mask_at(ink: &Ink, threshold: u8) -> Vec<bool> {
    ink.values.iter().map(|&value| value >= threshold).collect()
}

fn mask_of(ink: &Ink) -> Vec<bool> {
    let high = f32::from(percentile(&ink.values, 0.98));
    let threshold = (high * ink.fraction).max(6.0) as u8;
    ink.values.iter().map(|&value| value >= threshold).collect()
}

/// Remove runs longer than most of the frame: a horizon, a panel border or the
/// straight part of a reticle. They are not glyph strokes, and left in place
/// they weld every glyph into one component.
fn remove_long_runs(mask: &mut [bool], width: usize, height: usize) {
    let horizontal_limit = (width * 17 / 20).max(2);
    let vertical_limit = (height * 17 / 20).max(2);
    for y in 0..height {
        let mut start = 0;
        while start < width {
            if !mask[y * width + start] {
                start += 1;
                continue;
            }
            let mut end = start;
            while end < width && mask[y * width + end] {
                end += 1;
            }
            if end - start >= horizontal_limit {
                for x in start..end {
                    mask[y * width + x] = false;
                }
            }
            start = end;
        }
    }
    for x in 0..width {
        let mut start = 0;
        while start < height {
            if !mask[start * width + x] {
                start += 1;
                continue;
            }
            let mut end = start;
            while end < height && mask[end * width + x] {
                end += 1;
            }
            if end - start >= vertical_limit {
                for y in start..end {
                    mask[y * width + x] = false;
                }
            }
            start = end;
        }
    }
}

/// Fill enclosed background: a glyph drawn as an outline is a ring, and its
/// interior, the fill, changes with the scene. Filling it makes the silhouette
/// independent of whether the fill happens to be visible.
fn fill_holes(mask: &mut [bool], width: usize, height: usize) {
    if width == 0 || height == 0 {
        return;
    }
    let mut outside = vec![false; width * height];
    let mut stack: Vec<(usize, usize)> = Vec::new();
    for x in 0..width {
        for y in [0, height - 1] {
            let index = y * width + x;
            if !mask[index] && !outside[index] {
                outside[index] = true;
                stack.push((x, y));
            }
        }
    }
    for y in 0..height {
        for x in [0, width - 1] {
            let index = y * width + x;
            if !mask[index] && !outside[index] {
                outside[index] = true;
                stack.push((x, y));
            }
        }
    }
    while let Some((x, y)) = stack.pop() {
        for (dx, dy) in [(-1_i64, 0_i64), (1, 0), (0, -1), (0, 1)] {
            let nx = x as i64 + dx;
            let ny = y as i64 + dy;
            if nx < 0 || ny < 0 || nx >= width as i64 || ny >= height as i64 {
                continue;
            }
            let (nx, ny) = (nx as usize, ny as usize);
            let index = ny * width + nx;
            if !mask[index] && !outside[index] {
                outside[index] = true;
                stack.push((nx, ny));
            }
        }
    }
    for (index, inside) in mask.iter_mut().enumerate() {
        if !*inside && !outside[index] {
            *inside = true;
        }
    }
}

fn components_from_mask(mask: &[bool], width: usize, height: usize) -> Vec<Rect> {
    let mut seen = vec![false; width * height];
    let mut rects = Vec::new();
    for start_y in 0..height {
        for start_x in 0..width {
            let start = start_y * width + start_x;
            if !mask[start] || seen[start] {
                continue;
            }
            let mut stack = vec![(start_x, start_y)];
            seen[start] = true;
            let (mut left, mut top, mut right, mut bottom) = (start_x, start_y, start_x, start_y);
            let mut area = 0usize;
            while let Some((x, y)) = stack.pop() {
                area += 1;
                left = left.min(x);
                top = top.min(y);
                right = right.max(x);
                bottom = bottom.max(y);
                for (dx, dy) in [
                    (-1_i64, -1_i64),
                    (0, -1),
                    (1, -1),
                    (-1, 0),
                    (1, 0),
                    (-1, 1),
                    (0, 1),
                    (1, 1),
                ] {
                    let nx = x as i64 + dx;
                    let ny = y as i64 + dy;
                    if nx < 0 || ny < 0 || nx >= width as i64 || ny >= height as i64 {
                        continue;
                    }
                    let (nx, ny) = (nx as usize, ny as usize);
                    let index = ny * width + nx;
                    if mask[index] && !seen[index] {
                        seen[index] = true;
                        stack.push((nx, ny));
                    }
                }
            }
            let box_width = right - left + 1;
            let box_height = bottom - top + 1;
            if area < 6 || box_height < 5 || box_width < 2 {
                continue;
            }
            rects.push(Rect {
                x: left as u32,
                y: top as u32,
                width: box_width as u32,
                height: box_height as u32,
            });
        }
    }
    rects
}

/// Mask, merge, filter and split in one pass.
fn segment(ink: &Ink, expected_height: Option<f32>, glyph_width: Option<f32>) -> Segmented {
    let (width, height) = (ink.width as usize, ink.height as usize);
    let mut mask = mask_of(ink);
    remove_long_runs(&mut mask, width, height);
    fill_holes(&mut mask, width, height);
    let mut rects = components_from_mask(&mask, width, height);
    rects = merge_overlapping(rects);
    let height = expected_height.unwrap_or_else(|| median_height(&rects));
    rects = filter_height(rects, height);
    if let Some(glyph_width) = glyph_width {
        rects = split_wide(ink, rects, glyph_width);
    }
    Segmented { mask, rects }
}

/// Whether the boxes could be one font: similar heights, sane widths.
fn plausible(rects: &[Rect]) -> bool {
    if rects.is_empty() {
        return false;
    }
    let heights: Vec<f32> = rects.iter().map(|rect| rect.height as f32).collect();
    let widths: Vec<f32> = rects.iter().map(|rect| rect.width as f32).collect();
    let min_height = heights.iter().copied().fold(f32::MAX, f32::min);
    let max_height = heights.iter().copied().fold(0.0, f32::max);
    let min_width = widths.iter().copied().fold(f32::MAX, f32::min);
    let max_width = widths.iter().copied().fold(0.0, f32::max);
    max_height <= min_height * 1.6 && max_width <= min_width * 3.0
}

fn median_height(rects: &[Rect]) -> f32 {
    if rects.is_empty() {
        return 1.0;
    }
    let mut heights: Vec<u32> = rects.iter().map(|rect| rect.height).collect();
    heights.sort_unstable();
    heights[heights.len() / 2] as f32
}

/// Glyph boxes found with the colour signal, for a recogniser that classifies
/// each box on its own.
///
/// No templates and no calibration: the segmentation only has to find where a
/// glyph is, and the neural recogniser decides what it says.
#[must_use]
pub fn boxes(rgba: &[u8], width: u32, height: u32) -> Vec<Rect> {
    // HUD digits fill about two thirds of the crop; a crop with more than a
    // couple of text lines is not what this is for. The expected height is
    // what turns a field of noise fragments into no boxes at all.
    let expected = (height as f32 * 0.66).max(6.0);
    // Dark glyphs on a bright sky are the common case; only a highlighted
    // panel inverts them, and a bright pass on normal text finds edges rather
    // than glyphs. Use it only when the dark pass found nothing.
    let dark = boxes_for(&prepare(rgba, width, height), width, height, expected);
    if dark.is_empty() {
        boxes_for(
            &prepare_bright(rgba, width, height),
            width,
            height,
            expected,
        )
    } else {
        dark
    }
}

fn boxes_for(ink: &Ink, width: u32, height: u32, expected_height: f32) -> Vec<Rect> {
    // A washed-out frame has no glyphs, only noise. Without this guard the
    // noise passes the relative cut and the recogniser reads rubbish.
    let high = f32::from(percentile(&ink.values, 0.98));
    if high < 10.0 {
        return Vec::new();
    }
    let (w, h) = (width as usize, height as usize);
    let mut mask = mask_of(ink);
    remove_long_runs(&mut mask, w, h);
    fill_holes(&mut mask, w, h);
    let mut rects = components_from_mask(&mask, w, h);
    rects = merge_overlapping(rects);
    rects = filter_height(rects, expected_height);
    // Two digits can be welded by the glow; split a box that is clearly wider
    // than the others at the column with the least contrast.
    let mut widths: Vec<u32> = rects.iter().map(|rect| rect.width).collect();
    widths.sort_unstable();
    let width = widths.get(widths.len() / 2).copied().unwrap_or(1) as f32;
    rects = split_wide(ink, rects, width);
    // Reading order: line by line, left to right. A plain sort by (y, x) puts a
    // digit that sits two pixels higher before the one on its left.
    let mut ordered = Vec::with_capacity(rects.len());
    for mut line in group_lines(&rects) {
        line.sort_by_key(|rect| rect.x);
        ordered.extend(line);
    }
    ordered
}

/// Split components that hold more than one glyph.
///
/// A glow can weld two digits into one component; such a component is wider
/// than a single glyph, so cut it at the column with the least contrast near its
/// middle. Repeat until every piece is glyph-sized.
fn split_wide(ink: &Ink, rects: Vec<Rect>, glyph_width: f32) -> Vec<Rect> {
    let glyph_width = glyph_width.max(1.0);
    let mut out = Vec::new();
    let mut stack = rects;
    while let Some(rect) = stack.pop() {
        if rect.width < 4 || rect.width as f32 <= glyph_width * SPLIT_RATIO {
            out.push(rect);
            continue;
        }
        let low = rect.x + (rect.width as f32 * 0.3) as u32;
        let high = rect.x + (rect.width as f32 * 0.7) as u32;
        let mut best: Option<(u32, u64)> = None;
        for x in low..=high {
            if x <= rect.x || x >= rect.x + rect.width {
                continue;
            }
            let energy: u64 = (rect.y..rect.y + rect.height)
                .map(|y| u64::from(ink.value(x, y)))
                .sum();
            if best.is_none_or(|(_, best)| energy < best) {
                best = Some((x, energy));
            }
        }
        let Some((cut, _)) = best else {
            out.push(rect);
            continue;
        };
        stack.push(Rect {
            x: rect.x,
            y: rect.y,
            width: cut - rect.x,
            height: rect.height,
        });
        stack.push(Rect {
            x: cut,
            y: rect.y,
            width: rect.x + rect.width - cut,
            height: rect.height,
        });
    }
    out.sort_by_key(|rect| (rect.y, rect.x));
    out
}

fn group_lines(rects: &[Rect]) -> Vec<Vec<Rect>> {
    let mut sorted = rects.to_vec();
    sorted.sort_by_key(|rect| (rect.y, rect.x));
    let mut lines: Vec<Vec<Rect>> = Vec::new();
    for rect in sorted {
        let center = i64::from(rect.y) * 2 + i64::from(rect.height);
        let mut placed = false;
        for line in &mut lines {
            let top = line.iter().map(|rect| rect.y).min().unwrap_or(0);
            let bottom = line
                .iter()
                .map(|rect| rect.y + rect.height)
                .max()
                .unwrap_or(0);
            let line_center = i64::from(top) + i64::from(bottom);
            let tolerance = i64::from((bottom - top).max(rect.height));
            if (center - line_center).abs() <= tolerance {
                line.push(rect);
                placed = true;
                break;
            }
        }
        if !placed {
            lines.push(vec![rect]);
        }
    }
    for line in &mut lines {
        line.sort_by_key(|rect| rect.x);
    }
    lines.sort_by_key(|line| line.iter().map(|rect| rect.y).min().unwrap_or(0));
    lines
}

/// Scale a glyph box of the mask into the fixed grid.
fn normalise_mask(mask: &[bool], width: u32, height: u32, rect: Rect) -> Vec<u8> {
    let mut cells = vec![0_u8; GRID_WIDTH * GRID_HEIGHT];
    if rect.width == 0 || rect.height == 0 || width == 0 || height == 0 {
        return cells;
    }
    let scale =
        (GRID_WIDTH as f32 / rect.width as f32).min(GRID_HEIGHT as f32 / rect.height as f32);
    let drawn_width = (rect.width as f32 * scale).max(1.0);
    let drawn_height = (rect.height as f32 * scale).max(1.0);
    let offset_x = (GRID_WIDTH as f32 - drawn_width) / 2.0;
    let offset_y = (GRID_HEIGHT as f32 - drawn_height) / 2.0;
    for row in 0..GRID_HEIGHT {
        for column in 0..GRID_WIDTH {
            let source_x = (column as f32 + 0.5 - offset_x) / scale - 0.5;
            let source_y = (row as f32 + 0.5 - offset_y) / scale - 0.5;
            if source_x < 0.0 || source_y < 0.0 {
                continue;
            }
            let source_x = (source_x + 0.5) as u32;
            let source_y = (source_y + 0.5) as u32;
            if source_x >= rect.width || source_y >= rect.height {
                continue;
            }
            let x = rect.x + source_x;
            let y = rect.y + source_y;
            if x >= width || y >= height {
                continue;
            }
            if mask[(y * width + x) as usize] {
                cells[row * GRID_WIDTH + column] = 255;
            }
        }
    }
    cells
}

/// Normalised cross-correlation, insensitive to brightness and contrast.
fn similarity(cells: &[u8], template: &[u8]) -> f32 {
    if cells.len() != template.len() || cells.is_empty() {
        return 0.0;
    }
    let mut best = 0.0_f32;
    for dy in -1_i32..=1 {
        for dx in -1_i32..=1 {
            let score = ncc_shifted(cells, template, dx, dy);
            if score > best {
                best = score;
            }
        }
    }
    best
}

fn ncc_shifted(cells: &[u8], template: &[u8], dx: i32, dy: i32) -> f32 {
    let mut count = 0.0_f32;
    let mut sum_cells = 0.0_f32;
    let mut sum_template = 0.0_f32;
    let mut values = Vec::with_capacity(GRID_WIDTH * GRID_HEIGHT);
    for row in 0..GRID_HEIGHT {
        for column in 0..GRID_WIDTH {
            let target_x = column as i32 + dx;
            let target_y = row as i32 + dy;
            let cell = if target_x >= 0
                && target_y >= 0
                && (target_x as usize) < GRID_WIDTH
                && (target_y as usize) < GRID_HEIGHT
            {
                f32::from(cells[target_y as usize * GRID_WIDTH + target_x as usize])
            } else {
                0.0
            };
            let reference = f32::from(template[row * GRID_WIDTH + column]);
            values.push((cell, reference));
            count += 1.0;
            sum_cells += cell;
            sum_template += reference;
        }
    }
    if count == 0.0 {
        return 0.0;
    }
    let mean_cells = sum_cells / count;
    let mean_template = sum_template / count;
    let mut numerator = 0.0_f32;
    let mut norm_cells = 0.0_f32;
    let mut norm_template = 0.0_f32;
    for (cell, reference) in values {
        let cell = cell - mean_cells;
        let reference = reference - mean_template;
        numerator += cell * reference;
        norm_cells += cell * cell;
        norm_template += reference * reference;
    }
    if norm_cells <= f32::EPSILON || norm_template <= f32::EPSILON {
        0.0
    } else {
        numerator / (norm_cells.sqrt() * norm_template.sqrt())
    }
}

/// A label found once and searched for later.
///
/// The panel is a list whose rows move when a line appears or disappears (the
/// Mach row hides at low speed), so a fixed y for the digits is not reliable.
/// An anchor stores the label next to the digits — `ЛТЦ БКО`, `ДО БКО` — and the
/// offset from it to the digits. Each frame the label is found again and the
/// digits are read where they now are.
///
/// The template is the colour-distance patch itself, not a binary mask: a
/// threshold that suits a small label region does not suit a large search band,
/// while normalised correlation does not care about the threshold at all.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Anchor {
    /// Schema version.
    pub version: u32,
    /// Template set name this anchor belongs to.
    pub name: String,
    /// Label width in source pixels.
    pub label_width: u32,
    /// Label height in source pixels.
    pub label_height: u32,
    /// Colour-distance patch, row-major, `label_width * label_height` values.
    pub cells: Vec<u8>,
    /// Horizontal offset from the label to the value area.
    pub value_dx: i32,
    /// Vertical offset from the label to the value area.
    pub value_dy: i32,
    /// Value area width.
    pub value_width: u32,
    /// Value area height.
    pub value_height: u32,
    /// Blur radius used to build the patch; the search must use the same one.
    pub radius: u32,
    /// Colour direction of the label against its background.
    pub direction: [f32; 3],
}

/// Where the digits sit relative to the label's region origin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ValueArea {
    /// Horizontal offset from the label region's top-left.
    pub dx: i32,
    /// Vertical offset from the label region's top-left.
    pub dy: i32,
    /// Area width.
    pub width: u32,
    /// Area height.
    pub height: u32,
}

/// Anchor schema version.
pub const ANCHOR_VERSION: u32 = 3;
/// Minimum correlation for a label to be accepted.
const ANCHOR_MIN_SCORE: f32 = 0.45;

/// Where an anchor was found and at which scale.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AnchorHit {
    /// Correlation in `-1..=1`; below zero means no resemblance at all.
    pub score: f32,
    /// Label top-left in frame pixels.
    pub x: u32,
    /// Label top-left in frame pixels.
    pub y: u32,
    /// Scale at which the label matched; `1.0` is the calibrated size.
    pub scale: f32,
}

/// Integral images of an ink map, for O(1) window sums and variances.
struct Integral {
    stride: usize,
    sums: Vec<f64>,
    squares: Vec<f64>,
}

impl Integral {
    fn new(ink: &Ink) -> Self {
        let w = ink.width as usize;
        let h = ink.height as usize;
        let stride = w + 1;
        let mut sums = vec![0.0_f64; stride * (h + 1)];
        let mut squares = vec![0.0_f64; stride * (h + 1)];
        for y in 0..h {
            let mut row_sum = 0.0_f64;
            let mut row_sq = 0.0_f64;
            for x in 0..w {
                let value = f64::from(ink.values[y * w + x]);
                row_sum += value;
                row_sq += value * value;
                let index = (y + 1) * stride + x + 1;
                sums[index] = sums[y * stride + x + 1] + row_sum;
                squares[index] = squares[y * stride + x + 1] + row_sq;
            }
        }
        Self {
            stride,
            sums,
            squares,
        }
    }

    fn sum_rect(
        table: &[f64],
        stride: usize,
        x: usize,
        y: usize,
        width: usize,
        height: usize,
    ) -> f64 {
        let right = x + width;
        let bottom = y + height;
        table[bottom * stride + right] + table[y * stride + x]
            - table[y * stride + right]
            - table[bottom * stride + x]
    }

    fn rect_sum(&self, x: usize, y: usize, width: usize, height: usize) -> f64 {
        Self::sum_rect(&self.sums, self.stride, x, y, width, height)
    }

    fn rect_sum_sq(&self, x: usize, y: usize, width: usize, height: usize) -> f64 {
        Self::sum_rect(&self.squares, self.stride, x, y, width, height)
    }
}

impl Anchor {
    /// Cut a label template from a region.
    ///
    /// `value_dx` and `value_dy` are the offsets from the *region's* top-left to
    /// the value area; the patch is cropped to the label ink, so the stored
    /// offsets are relative to the label itself.
    ///
    /// # Errors
    ///
    /// [`GlyphError::Empty`] when the region has no ink.
    pub fn calibrate(
        name: &str,
        rgba: &[u8],
        width: u32,
        height: u32,
        value: ValueArea,
    ) -> Result<Self, GlyphError> {
        let radius = (height / 6).max(4);
        let differences = color_difference(rgba, width, height, radius as usize);
        let direction = estimate_direction(&differences, 0.02);
        let ink = projection_ink(rgba, width, height, direction, radius as usize);
        // A tight cut for the crop: the patch should hold the glyphs, not the
        // background around them, or the search would match the scenery.
        let high = f32::from(percentile(&ink.values, 0.98));
        let threshold = (high * 0.75).max(8.0) as u8;
        let mut mask = mask_at(&ink, threshold);
        fill_holes(&mut mask, width as usize, height as usize);
        let Some(bbox) = mask_bbox(&mask, width as usize, height as usize) else {
            return Err(GlyphError::Empty);
        };
        let mut cells = Vec::with_capacity((bbox.width * bbox.height) as usize);
        for y in bbox.y..bbox.y + bbox.height {
            for x in bbox.x..bbox.x + bbox.width {
                cells.push(ink.value(x, y));
            }
        }
        Ok(Self {
            version: ANCHOR_VERSION,
            name: name.to_string(),
            label_width: bbox.width,
            label_height: bbox.height,
            cells,
            value_dx: value.dx - bbox.x as i32,
            value_dy: value.dy - bbox.y as i32,
            value_width: value.width,
            value_height: value.height,
            radius,
            direction,
        })
    }

    /// Load an anchor from JSON.
    ///
    /// # Errors
    ///
    /// [`GlyphError::Io`], [`GlyphError::Json`] or [`GlyphError::Template`].
    pub fn load(path: &Path) -> Result<Self, GlyphError> {
        let text = std::fs::read_to_string(path)?;
        let anchor: Self = serde_json::from_str(&text)?;
        anchor.validate()?;
        Ok(anchor)
    }

    /// Save the anchor as pretty JSON.
    ///
    /// # Errors
    ///
    /// [`GlyphError::Io`] or [`GlyphError::Json`].
    pub fn save(&self, path: &Path) -> Result<(), GlyphError> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let text = serde_json::to_string_pretty(self)?;
        std::fs::write(path, text)?;
        Ok(())
    }

    /// Check the stored shape.
    ///
    /// # Errors
    ///
    /// [`GlyphError::Template`] when the patch or size is inconsistent.
    pub fn validate(&self) -> Result<(), GlyphError> {
        if self.version != ANCHOR_VERSION {
            return Err(GlyphError::Template {
                name: self.name.clone(),
                reason: format!("anchor schema {}, expected {ANCHOR_VERSION}", self.version),
            });
        }
        if self.label_width == 0
            || self.label_height == 0
            || self.cells.len() != (self.label_width * self.label_height) as usize
        {
            return Err(GlyphError::Template {
                name: self.name.clone(),
                reason: "label patch does not match the label size".to_string(),
            });
        }
        Ok(())
    }

    /// Find the label in a frame; returns its top-left corner in frame pixels.
    #[must_use]
    pub fn find(&self, rgba: &[u8], width: u32, height: u32) -> Option<(u32, u32)> {
        let hit = self.search(rgba, width, height);
        (hit.score >= ANCHOR_MIN_SCORE).then_some((hit.x, hit.y))
    }

    /// The best match in the frame, at the calibrated size or a little around
    /// it: the HUD scale changes with the aircraft and the view.
    #[must_use]
    pub fn search(&self, rgba: &[u8], width: u32, height: u32) -> AnchorHit {
        self.search_bounded(rgba, width, height, None, 1.0)
    }

    /// Search a frame captured at another resolution. `base_scale` is the
    /// current window height divided by the calibration window height; the
    /// usual ±15% HUD-scale variation is searched around it, and
    /// [`AnchorHit::scale`] stays absolute so value offsets scale correctly.
    #[must_use]
    pub fn search_scaled(
        &self,
        rgba: &[u8],
        width: u32,
        height: u32,
        base_scale: f32,
    ) -> AnchorHit {
        self.search_bounded(rgba, width, height, None, base_scale)
    }

    /// Search around a previous hit first. Returns a match with score 0 when
    /// nothing in that neighbourhood resembles the label; callers can then
    /// fall back to [`Self::search`] for the full band.
    #[must_use]
    pub fn search_near(
        &self,
        rgba: &[u8],
        width: u32,
        height: u32,
        hint_x: u32,
        hint_y: u32,
        radius: u32,
    ) -> AnchorHit {
        self.search_bounded(rgba, width, height, Some((hint_x, hint_y, radius)), 1.0)
    }

    /// Like [`Self::search_near`], for a frame at another resolution.
    #[must_use]
    pub fn search_near_scaled(
        &self,
        rgba: &[u8],
        width: u32,
        height: u32,
        base_scale: f32,
        hint: (u32, u32, u32),
    ) -> AnchorHit {
        self.search_bounded(rgba, width, height, Some(hint), base_scale)
    }

    fn search_bounded(
        &self,
        rgba: &[u8],
        width: u32,
        height: u32,
        bounds: Option<(u32, u32, u32)>,
        base_scale: f32,
    ) -> AnchorHit {
        let mut best = AnchorHit {
            score: 0.0,
            x: 0,
            y: 0,
            scale: 1.0,
        };
        if self.validate().is_err() {
            return best;
        }
        let base_scale = if base_scale.is_finite() {
            base_scale.clamp(0.1, 8.0)
        } else {
            1.0
        };
        let ink = projection_ink(rgba, width, height, self.direction, self.radius as usize);
        let integral = Integral::new(&ink);
        for relative in [1.0_f32, 0.92, 1.08, 0.85, 1.15] {
            let hit = self.search_at(&ink, &integral, relative * base_scale, bounds);
            if hit.score > best.score {
                best = hit;
            }
            if best.score >= 0.7 {
                break;
            }
        }
        best
    }

    fn search_at(
        &self,
        ink: &Ink,
        integral: &Integral,
        scale: f32,
        bounds: Option<(u32, u32, u32)>,
    ) -> AnchorHit {
        let w = ink.width as usize;
        let h = ink.height as usize;
        let (patch, tw, th) = self.scaled_patch(scale);
        if tw > w || th > h {
            return AnchorHit {
                score: 0.0,
                x: 0,
                y: 0,
                scale,
            };
        }
        let mean_template =
            patch.iter().map(|&value| f32::from(value)).sum::<f32>() / patch.len() as f32;
        let centered: Vec<f32> = patch
            .iter()
            .map(|&value| f32::from(value) - mean_template)
            .collect();
        let template_norm: f64 = centered
            .iter()
            .map(|&value| f64::from(value) * f64::from(value))
            .sum::<f64>()
            .sqrt();
        if template_norm <= f64::from(f32::EPSILON) {
            return AnchorHit {
                score: 0.0,
                x: 0,
                y: 0,
                scale,
            };
        }
        let (min_x, max_x, min_y, max_y) = match bounds {
            None => (0, w - tw, 0, h - th),
            Some((hint_x, hint_y, radius)) => {
                let max_x = (w - tw) as u32;
                let max_y = (h - th) as u32;
                let min_x = hint_x.saturating_sub(radius).min(max_x) as usize;
                let max_x = hint_x.saturating_add(radius).min(max_x) as usize;
                let min_y = hint_y.saturating_sub(radius).min(max_y) as usize;
                let max_y = hint_y.saturating_add(radius).min(max_y) as usize;
                (min_x, max_x, min_y, max_y)
            }
        };
        if min_x > max_x || min_y > max_y {
            return AnchorHit {
                score: 0.0,
                x: 0,
                y: 0,
                scale,
            };
        }
        let mut best = AnchorHit {
            score: 0.0,
            x: 0,
            y: 0,
            scale,
        };
        let n = (tw * th) as f64;
        for y in min_y..=max_y {
            for x in min_x..=max_x {
                // Sliding-window sums come from the integral images; only the
                // correlation itself walks the template.
                let sum = integral.rect_sum(x, y, tw, th);
                let sum_sq = integral.rect_sum_sq(x, y, tw, th);
                let variance = sum_sq - sum * sum / n;
                if variance <= f64::from(f32::EPSILON) {
                    continue;
                }
                let mut numerator = 0.0_f64;
                for row in 0..th {
                    let start = (y + row) * w + x;
                    let ink_row = &ink.values[start..start + tw];
                    let template_row = &centered[row * tw..(row + 1) * tw];
                    for (&pixel, &template) in ink_row.iter().zip(template_row) {
                        numerator += f64::from(pixel) * f64::from(template);
                    }
                }
                let score = numerator / (variance.sqrt() * template_norm);
                if score > f64::from(best.score) {
                    best = AnchorHit {
                        score: score.clamp(-1.0, 1.0) as f32,
                        x: x as u32,
                        y: y as u32,
                        scale,
                    };
                }
            }
        }
        best
    }

    fn scaled_patch(&self, scale: f32) -> (Vec<u8>, usize, usize) {
        let source_width = self.label_width as usize;
        let source_height = self.label_height as usize;
        let width = ((source_width as f32 * scale).round() as usize).max(2);
        let height = ((source_height as f32 * scale).round() as usize).max(2);
        let mut patch = vec![0_u8; width * height];
        for row in 0..height {
            for column in 0..width {
                let source_x = (((column as f32 + 0.5) / scale - 0.5).round() as isize)
                    .clamp(0, source_width as isize - 1) as usize;
                let source_y = (((row as f32 + 0.5) / scale - 0.5).round() as isize)
                    .clamp(0, source_height as isize - 1) as usize;
                patch[row * width + column] = self.cells[source_y * source_width + source_x];
            }
        }
        (patch, width, height)
    }

    /// Where the value area is when the label is at `(x, y)` at its calibrated
    /// size.
    #[must_use]
    pub fn value_rect(&self, x: u32, y: u32) -> Rect {
        self.value_rect_at(x, y, 1.0)
    }

    /// Where the value area is when the label matched at `scale`.
    #[must_use]
    pub fn value_rect_at(&self, x: u32, y: u32, scale: f32) -> Rect {
        Rect {
            x: (x as f32 + self.value_dx as f32 * scale).max(0.0) as u32,
            y: (y as f32 + self.value_dy as f32 * scale).max(0.0) as u32,
            width: ((self.value_width as f32 * scale).round() as u32).max(1),
            height: ((self.value_height as f32 * scale).round() as u32).max(1),
        }
    }
}

fn mask_bbox(mask: &[bool], width: usize, height: usize) -> Option<Rect> {
    let (mut left, mut top, mut right, mut bottom) = (width, height, 0, 0);
    let mut any = false;
    for y in 0..height {
        for x in 0..width {
            if mask[y * width + x] {
                any = true;
                left = left.min(x);
                top = top.min(y);
                right = right.max(x);
                bottom = bottom.max(y);
            }
        }
    }
    any.then(|| Rect {
        x: left as u32,
        y: top as u32,
        width: (right - left + 1) as u32,
        height: (bottom - top + 1) as u32,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIGITS: [&[&str]; 10] = [
        &[
            "#####", "#...#", "#...#", "#...#", "#...#", "#...#", "#####",
        ],
        &[
            "..#..", ".##..", "..#..", "..#..", "..#..", "..#..", "#####",
        ],
        &[
            "#####", "....#", "....#", "#####", "#....", "#....", "#####",
        ],
        &[
            "#####", "....#", "....#", "#####", "....#", "....#", "#####",
        ],
        &[
            "#...#", "#...#", "#...#", "#####", "....#", "....#", "....#",
        ],
        &[
            "#####", "#....", "#....", "#####", "....#", "....#", "#####",
        ],
        &[
            "#####", "#....", "#....", "#####", "#...#", "#...#", "#####",
        ],
        &[
            "#####", "....#", "....#", "...#.", "..#..", "..#..", "..#..",
        ],
        &[
            "#####", "#...#", "#...#", "#####", "#...#", "#...#", "#####",
        ],
        &[
            "#####", "#...#", "#...#", "#####", "....#", "....#", "#####",
        ],
    ];

    #[derive(Clone, Copy)]
    struct Style {
        scale: u32,
        offset: u32,
        glyph: u8,
        interior: u8,
        halo: u8,
        noise: u8,
        color: Option<(u8, u8, u8)>,
        texture: bool,
    }

    impl Default for Style {
        fn default() -> Self {
            Self {
                scale: 3,
                offset: 4,
                glyph: 90,
                interior: 90,
                halo: 0,
                noise: 0,
                color: None,
                texture: false,
            }
        }
    }

    fn render(text: &str, style: Style) -> (Vec<u8>, u32, u32) {
        let glyphs = text.chars().count() as u32;
        let gap = style.scale;
        let width = style.offset * 2 + glyphs * 5 * style.scale + (glyphs - 1) * gap;
        let height = style.offset * 2 + 7 * style.scale;
        let background = |x: u32, y: u32| 140 + ((x * 3 + y * 5) % 17) as u8;
        let mut rgba = vec![0_u8; (width * height * 4) as usize];
        for y in 0..height {
            for x in 0..width {
                let value = background(x, y);
                write_pixel(&mut rgba, width, x, y, value);
            }
        }
        if style.texture {
            // Coarse *coloured* texture: the scenery behind the panel has its own
            // colours, which the generic colour distance cannot tell from a HUD.
            for y in 0..height {
                for x in 0..width {
                    let index = ((y * width + x) * 4) as usize;
                    let shift = [
                        (x * 13 + y * 7) % 41,
                        (x * 7 + y * 11) % 37,
                        (x * 17 + y * 3) % 43,
                    ];
                    for channel in 0..3 {
                        let value = (i32::from(rgba[index + channel]) + shift[channel] as i32 - 20)
                            .clamp(0, 255) as u8;
                        rgba[index + channel] = value;
                    }
                }
            }
        }
        // Glow first, so glyph pixels overwrite it.
        if style.halo > 0 {
            for (position, ch) in text.chars().enumerate() {
                let digit = ch.to_digit(10).unwrap_or(0) as usize;
                let origin_x = style.offset + position as u32 * (5 * style.scale + gap);
                for (row, pattern) in DIGITS[digit].iter().enumerate() {
                    for (column, symbol) in pattern.chars().enumerate() {
                        if symbol != '#' {
                            continue;
                        }
                        for dy in 0..style.scale {
                            for dx in 0..style.scale {
                                let x = origin_x + column as u32 * style.scale + dx;
                                let y = style.offset + row as u32 * style.scale + dy;
                                for (ox, oy) in [(-1_i32, 0), (1, 0), (0, -1), (0, 1)] {
                                    let nx = x as i32 + ox;
                                    let ny = y as i32 + oy;
                                    if nx < 0 || ny < 0 || nx >= width as i32 || ny >= height as i32
                                    {
                                        continue;
                                    }
                                    write_pixel(&mut rgba, width, nx as u32, ny as u32, style.halo);
                                }
                            }
                        }
                    }
                }
            }
        }
        for (position, ch) in text.chars().enumerate() {
            let digit = ch.to_digit(10).unwrap_or(0) as usize;
            let origin_x = style.offset + position as u32 * (5 * style.scale + gap);
            for (row, pattern) in DIGITS[digit].iter().enumerate() {
                for (column, symbol) in pattern.chars().enumerate() {
                    if symbol != '#' {
                        continue;
                    }
                    let inside =
                        [(0_i32, -1_i32), (0, 1), (-1, 0), (1, 0)]
                            .iter()
                            .all(|(dx, dy)| {
                                let x = column as i32 + dx;
                                let y = row as i32 + dy;
                                y >= 0
                                    && x >= 0
                                    && (y as usize) < DIGITS[digit].len()
                                    && (x as usize) < DIGITS[digit][0].len()
                                    && DIGITS[digit][y as usize].as_bytes()[x as usize] == b'#'
                            });
                    let base = if inside { style.interior } else { style.glyph };
                    let value = base.saturating_add(style.noise);
                    let color = style.color.unwrap_or((value, value, value));
                    for dy in 0..style.scale {
                        for dx in 0..style.scale {
                            let x = origin_x + column as u32 * style.scale + dx;
                            let y = style.offset + row as u32 * style.scale + dy;
                            write_color(&mut rgba, width, x, y, color);
                        }
                    }
                }
            }
        }
        (rgba, width, height)
    }

    fn write_pixel(rgba: &mut [u8], width: u32, x: u32, y: u32, value: u8) {
        write_color(rgba, width, x, y, (value, value, value));
    }

    fn write_color(rgba: &mut [u8], width: u32, x: u32, y: u32, color: (u8, u8, u8)) {
        let index = ((y * width + x) * 4) as usize;
        rgba[index] = color.0;
        rgba[index + 1] = color.1;
        rgba[index + 2] = color.2;
        rgba[index + 3] = 255;
    }

    /// Blend the frame towards the background, as a fading panel does.
    fn faded(rgba: &[u8], factor: f32) -> Vec<u8> {
        rgba.chunks_exact(4)
            .flat_map(|pixel| {
                let value = (148.0 + (f32::from(pixel[0]) - 148.0) * factor)
                    .round()
                    .clamp(0.0, 255.0) as u8;
                [value, value, value, 255]
            })
            .collect()
    }

    fn shifted(rgba: &[u8], width: u32, height: u32, dx: u32, dy: u32) -> (Vec<u8>, u32, u32) {
        let width = width + dx;
        let height = height + dy;
        let mut out = vec![150_u8; (width * height * 4) as usize];
        for y in 0..height {
            for x in 0..width {
                let source_x = x.checked_sub(dx);
                let source_y = y.checked_sub(dy);
                if let (Some(source_x), Some(source_y)) = (source_x, source_y) {
                    let index = ((source_y * (width - dx) + source_x) * 4) as usize;
                    write_pixel(&mut out, width, x, y, rgba[index]);
                }
            }
        }
        (out, width, height)
    }

    #[test]
    fn calibrate_then_read_digits() {
        let (rgba, width, height) = render("360", Style::default());
        let set = TemplateSet::calibrate("digits", &rgba, width, height, "360").expect("calibrate");
        assert_eq!(set.characters(), vec!['0', '3', '6']);

        let (rgba, width, height) = render(
            "360",
            Style {
                offset: 5,
                noise: 6,
                ..Style::default()
            },
        );
        let reading = set.read(&rgba, width, height).expect("read");
        let line = reading.first_line().expect("line");
        assert_eq!(line.raw_text(), "360", "{:?}", line.glyphs);
        assert!(line.confidence() > 0.9, "{}", line.confidence());
    }

    #[test]
    fn a_hollow_frame_matches_solid_templates() {
        let (rgba, width, height) = render("36", Style::default());
        let set = TemplateSet::calibrate("digits", &rgba, width, height, "36").expect("calibrate");
        let (rgba, width, height) = render(
            "36",
            Style {
                glyph: 100,
                interior: 138,
                ..Style::default()
            },
        );
        let reading = set.read(&rgba, width, height).expect("read");
        let line = reading.first_line().expect("line");
        assert_eq!(line.raw_text(), "36", "{:?}", line.glyphs);
    }

    #[test]
    fn a_solid_frame_matches_hollow_templates() {
        let (rgba, width, height) = render(
            "128",
            Style {
                glyph: 100,
                interior: 138,
                ..Style::default()
            },
        );
        let set = TemplateSet::calibrate("digits", &rgba, width, height, "128").expect("calibrate");
        let (rgba, width, height) = render("128", Style::default());
        let reading = set.read(&rgba, width, height).expect("read");
        let line = reading.first_line().expect("line");
        assert_eq!(line.raw_text(), "128", "{:?}", line.glyphs);
    }

    #[test]
    fn a_blue_glyph_on_a_grey_band_is_read() {
        // The failing live frame: the panel over a horizon, so the glyph
        // luminance matches the scenery. Only the blue chroma tells them apart.
        let style = Style {
            texture: true,
            color: Some((60, 110, 150)),
            ..Style::default()
        };
        let (rgba, width, height) = render("36", style);
        let set = TemplateSet::calibrate("digits", &rgba, width, height, "36").expect("calibrate");
        let reading = set.read(&rgba, width, height).expect("read");
        let line = reading.first_line().expect("line");
        assert_eq!(line.raw_text(), "36", "{:?}", line.glyphs);
        assert!(line.confidence() > 0.85, "{}", line.confidence());
    }

    #[test]
    fn a_red_glyph_on_a_coloured_field_is_read() {
        let style = Style {
            texture: true,
            color: Some((200, 60, 60)),
            ..Style::default()
        };
        let (rgba, width, height) = render("36", style);
        let set = TemplateSet::calibrate("digits", &rgba, width, height, "36").expect("calibrate");
        let reading = set.read(&rgba, width, height).expect("read");
        let line = reading.first_line().expect("line");
        assert_eq!(line.raw_text(), "36", "{:?}", line.glyphs);
    }

    #[test]
    fn a_faded_frame_still_reads() {
        let (rgba, width, height) = render("36", Style::default());
        let set = TemplateSet::calibrate("digits", &rgba, width, height, "36").expect("calibrate");
        for factor in [0.5, 0.35] {
            let (rgba, width, height) = render("36", Style::default());
            let faded = faded(&rgba, factor);
            let reading = set.read(&faded, width, height).expect("read");
            let line = reading.first_line().expect("line");
            assert_eq!(line.raw_text(), "36", "factor {factor}: {:?}", line.glyphs);
        }
    }

    #[test]
    fn an_inverted_highlight_still_reads() {
        let (rgba, width, height) = render("36", Style::default());
        let set = TemplateSet::calibrate("digits", &rgba, width, height, "36").expect("calibrate");
        let inverted: Vec<u8> = rgba
            .chunks_exact(4)
            .flat_map(|pixel| {
                let value = 255 - pixel[0];
                [value, value, value, 255]
            })
            .collect();
        let reading = set.read(&inverted, width, height).expect("read");
        let line = reading.first_line().expect("line");
        assert_eq!(line.raw_text(), "36", "{:?}", line.glyphs);
    }

    #[test]
    fn overlapping_fragments_merge_and_noise_is_filtered() {
        let fragment = Rect {
            x: 2,
            y: 3,
            width: 4,
            height: 5,
        };
        let glyph = Rect {
            x: 0,
            y: 0,
            width: 12,
            height: 16,
        };
        let merged = merge_overlapping(vec![fragment, glyph]);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].width, 12);
        assert_eq!(merged[0].height, 16);

        let tall = Rect {
            x: 20,
            y: 0,
            width: 3,
            height: 23,
        };
        let kept = filter_height(vec![glyph, tall], 16.0);
        assert_eq!(kept, vec![glyph]);
    }

    #[test]
    fn a_slightly_larger_hud_still_reads() {
        let (rgba, width, height) = render("36", Style::default());
        let set = TemplateSet::calibrate("digits", &rgba, width, height, "36").expect("calibrate");
        let (rgba, width, height) = render(
            "36",
            Style {
                scale: 4,
                ..Style::default()
            },
        );
        let reading = set.read(&rgba, width, height).expect("read");
        let line = reading.first_line().expect("line");
        assert_eq!(line.raw_text(), "36", "{:?}", line.glyphs);
    }

    fn blit(
        dst: &mut [u8],
        dst_width: u32,
        src: &[u8],
        src_width: u32,
        src_height: u32,
        x0: u32,
        y0: u32,
    ) {
        for y in 0..src_height {
            for x in 0..src_width {
                let from = ((y * src_width + x) * 4) as usize;
                let to = (((y + y0) * dst_width + x + x0) * 4) as usize;
                dst[to..to + 4].copy_from_slice(&src[from..from + 4]);
            }
        }
    }

    #[test]
    fn an_anchor_finds_a_shifted_label() {
        let (label, label_width, label_height) = render("36", Style::default());
        let anchor = Anchor::calibrate(
            "test",
            &label,
            label_width,
            label_height,
            ValueArea {
                dx: 70,
                dy: 0,
                width: 20,
                height: 20,
            },
        )
        .expect("calibrate");

        let (frame_width, frame_height) = (160_u32, 70_u32);
        let mut frame = vec![0_u8; (frame_width * frame_height * 4) as usize];
        for y in 0..frame_height {
            for x in 0..frame_width {
                let value = 140 + ((x * 3 + y * 5) % 17) as u8;
                write_pixel(&mut frame, frame_width, x, y, value);
            }
        }
        blit(
            &mut frame,
            frame_width,
            &label,
            label_width,
            label_height,
            30,
            20,
        );
        let (x, y) = anchor
            .find(&frame, frame_width, frame_height)
            .expect("found");
        let rect = anchor.value_rect(x, y);
        assert_eq!((rect.x, rect.y), (100, 20));
        assert_eq!((rect.width, rect.height), (20, 20));
        let near = anchor.search_near(&frame, frame_width, frame_height, 28, 18, 8);
        assert_eq!((near.x, near.y), (x, y));
        assert!(near.score >= ANCHOR_MIN_SCORE);
    }

    #[test]
    fn an_anchor_finds_itself() {
        let (label, label_width, label_height) = render("36", Style::default());
        let anchor = Anchor::calibrate(
            "test",
            &label,
            label_width,
            label_height,
            ValueArea {
                dx: 70,
                dy: 0,
                width: 20,
                height: 20,
            },
        )
        .expect("calibrate");
        let found = anchor.find(&label, label_width, label_height);
        assert!(found.is_some(), "not found in its own frame");
    }

    fn rescale(rgba: &[u8], width: u32, height: u32, factor: f32) -> (Vec<u8>, u32, u32) {
        let new_width = ((width as f32 * factor).round() as u32).max(1);
        let new_height = ((height as f32 * factor).round() as u32).max(1);
        let mut out = vec![0_u8; (new_width * new_height * 4) as usize];
        for y in 0..new_height {
            for x in 0..new_width {
                let source_x = ((x as f32 + 0.5) / factor).min(width as f32 - 1.0) as u32;
                let source_y = ((y as f32 + 0.5) / factor).min(height as f32 - 1.0) as u32;
                let from = ((source_y * width + source_x) * 4) as usize;
                let to = ((y * new_width + x) * 4) as usize;
                out[to..to + 4].copy_from_slice(&rgba[from..from + 4]);
            }
        }
        (out, new_width, new_height)
    }

    #[test]
    fn an_anchor_finds_a_label_at_another_resolution() {
        let (label, label_width, label_height) = render("36", Style::default());
        let anchor = Anchor::calibrate(
            "test",
            &label,
            label_width,
            label_height,
            ValueArea {
                dx: 70,
                dy: 0,
                width: 20,
                height: 20,
            },
        )
        .expect("calibrate");
        let (big, big_width, big_height) = rescale(&label, label_width, label_height, 2.0);
        let (frame_width, frame_height) = (320_u32, 140_u32);
        let mut frame = vec![0_u8; (frame_width * frame_height * 4) as usize];
        for y in 0..frame_height {
            for x in 0..frame_width {
                let value = 140 + ((x * 3 + y * 5) % 17) as u8;
                write_pixel(&mut frame, frame_width, x, y, value);
            }
        }
        blit(&mut frame, frame_width, &big, big_width, big_height, 60, 40);
        let hit = anchor.search_scaled(&frame, frame_width, frame_height, 2.0);
        assert!(hit.score >= ANCHOR_MIN_SCORE, "score {}", hit.score);
        assert!((hit.scale - 2.0).abs() < 0.25, "scale {}", hit.scale);
    }

    #[test]
    fn an_anchor_finds_a_slightly_smaller_label() {
        let (label, label_width, label_height) = render("36", Style::default());
        let anchor = Anchor::calibrate(
            "test",
            &label,
            label_width,
            label_height,
            ValueArea {
                dx: 70,
                dy: 0,
                width: 20,
                height: 20,
            },
        )
        .expect("calibrate");
        let (small, small_width, small_height) = rescale(&label, label_width, label_height, 0.9);

        let (frame_width, frame_height) = (160_u32, 70_u32);
        let mut frame = vec![0_u8; (frame_width * frame_height * 4) as usize];
        for y in 0..frame_height {
            for x in 0..frame_width {
                let value = 140 + ((x * 3 + y * 5) % 17) as u8;
                write_pixel(&mut frame, frame_width, x, y, value);
            }
        }
        blit(
            &mut frame,
            frame_width,
            &small,
            small_width,
            small_height,
            30,
            20,
        );
        let hit = anchor.search(&frame, frame_width, frame_height);
        assert!(hit.score >= 0.6, "score {}", hit.score);
        assert!(hit.scale < 0.99, "scale {}", hit.scale);
        let rect = anchor.value_rect_at(hit.x, hit.y, hit.scale);
        assert!((rect.x as i32 - 95).abs() <= 8, "x {}", rect.x);
    }

    #[test]
    fn an_anchor_rejects_a_frame_without_its_label() {
        let (label, label_width, label_height) = render("36", Style::default());
        let anchor = Anchor::calibrate(
            "test",
            &label,
            label_width,
            label_height,
            ValueArea {
                dx: 70,
                dy: 0,
                width: 20,
                height: 20,
            },
        )
        .expect("calibrate");
        let (frame_width, frame_height) = (120_u32, 60_u32);
        let frame = vec![150_u8; (frame_width * frame_height * 4) as usize];
        assert!(anchor.find(&frame, frame_width, frame_height).is_none());
    }

    #[test]
    fn a_shifted_frame_still_reads() {
        let (rgba, width, height) = render("36", Style::default());
        let set = TemplateSet::calibrate("digits", &rgba, width, height, "36").expect("calibrate");
        let (rgba, width, height) = shifted(&rgba, width, height, 2, 1);
        let reading = set.read(&rgba, width, height).expect("read");
        assert_eq!(reading.first_line().expect("line").raw_text(), "36");
    }

    #[test]
    fn a_glow_that_welds_digits_is_split() {
        let (rgba, width, height) = render(
            "36",
            Style {
                halo: 136,
                ..Style::default()
            },
        );
        let set = TemplateSet::calibrate("digits", &rgba, width, height, "36").expect("calibrate");
        assert_eq!(set.characters(), vec!['3', '6']);

        let (rgba, width, height) = render("36", Style::default());
        let reading = set.read(&rgba, width, height).expect("read");
        assert_eq!(reading.first_line().expect("line").raw_text(), "36");
    }

    #[test]
    fn merging_keeps_earlier_characters() {
        let (rgba, width, height) = render("36", Style::default());
        let mut set = TemplateSet::calibrate("digits", &rgba, width, height, "36").expect("36");
        let (rgba, width, height) = render("128", Style::default());
        let more = TemplateSet::calibrate("digits", &rgba, width, height, "128").expect("128");
        set.merge(&more);
        assert_eq!(set.characters(), vec!['1', '2', '3', '6', '8']);

        let (rgba, width, height) = render("36", Style::default());
        let reading = set.read(&rgba, width, height).expect("read");
        assert_eq!(reading.first_line().expect("line").raw_text(), "36");
    }

    #[test]
    fn calibrate_rejects_a_text_mismatch() {
        let (rgba, width, height) = render("36", Style::default());
        let error = TemplateSet::calibrate("digits", &rgba, width, height, "368")
            .expect_err("should not calibrate");
        assert!(
            matches!(
                error,
                GlyphError::Count {
                    found: 2,
                    expected: 3
                }
            ),
            "{error:?}"
        );
    }

    #[test]
    fn calibrate_rejects_two_lines() {
        let (rgba, width, height) = render(
            "36",
            Style {
                scale: 2,
                ..Style::default()
            },
        );
        let mut both = vec![0_u8; (width * height * 2 * 4) as usize];
        both[..rgba.len()].copy_from_slice(&rgba);
        both[rgba.len()..rgba.len() * 2].copy_from_slice(&rgba);
        let error = TemplateSet::calibrate("digits", &both, width, height * 2, "3636")
            .expect_err("should not calibrate");
        assert!(matches!(error, GlyphError::MultipleLines(2)));
    }

    #[test]
    fn templates_roundtrip_through_json() {
        let (rgba, width, height) = render("128", Style::default());
        let set = TemplateSet::calibrate("digits", &rgba, width, height, "128").expect("calibrate");
        let dir = std::env::temp_dir().join(format!("wtaid-glyphs-{}", std::process::id()));
        let path = dir.join("digits.json");
        set.save(&path).expect("save");
        let loaded = TemplateSet::load(&path).expect("load");
        assert_eq!(set, loaded);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn old_schema_templates_are_rejected() {
        let (rgba, width, height) = render("36", Style::default());
        let mut set = TemplateSet::calibrate("old", &rgba, width, height, "36").expect("calibrate");
        set.version = 1;
        let error = set.validate().expect_err("should reject");
        assert!(matches!(error, GlyphError::Template { name, .. } if name == "old"));
    }

    #[test]
    fn unknown_glyphs_are_flagged() {
        let (rgba, width, height) = render("17", Style::default());
        let set = TemplateSet::calibrate("digits", &rgba, width, height, "17").expect("calibrate");

        let (rgba, width, height) = render("4", Style::default());
        let reading = set.read(&rgba, width, height).expect("read");
        let line = reading.first_line().expect("line");
        assert!(line.confidence() < 0.8, "{}", line.confidence());
    }

    #[test]
    fn continuity_prefers_the_previous_count() {
        let glyph = |ch: char, score: f32, alternative: char, alternative_score: f32| GlyphMatch {
            ch,
            score,
            alternatives: vec![(alternative, alternative_score)],
            rect: Rect {
                x: 0,
                y: 0,
                width: 8,
                height: 14,
            },
        };
        let line = Line {
            glyphs: vec![
                glyph('1', 0.99, '7', 0.80),
                glyph('2', 0.99, '7', 0.80),
                glyph('0', 0.90, '8', 0.88),
            ],
        };
        let decoded = decode_number(&line, Some(128));
        assert_eq!(decoded.text, "128");
        assert_eq!(decoded.value, Some(128));

        let decoded = decode_number(&line, Some(120));
        assert_eq!(decoded.text, "120");
        assert_eq!(decoded.value, Some(120));
    }

    #[test]
    fn tracker_rejects_a_rise_until_it_repeats() {
        let mut tracker = CounterTracker::new();
        let decoded = |value: i64| Decoded {
            text: value.to_string(),
            value: Some(value),
            confidence: 0.9,
        };
        assert_eq!(
            tracker.update(&decoded(36)),
            Tracked::Accepted {
                text: "36".to_string(),
                changed: true
            }
        );
        assert_eq!(
            tracker.update(&decoded(35)),
            Tracked::Accepted {
                text: "35".to_string(),
                changed: true
            }
        );
        assert_eq!(
            tracker.update(&decoded(40)),
            Tracked::Rejected {
                text: "40".to_string()
            }
        );
        assert_eq!(
            tracker.update(&decoded(40)),
            Tracked::Rejected {
                text: "40".to_string()
            }
        );
        assert_eq!(
            tracker.update(&decoded(40)),
            Tracked::Accepted {
                text: "40".to_string(),
                changed: true
            }
        );
        assert_eq!(tracker.previous(), Some(40));
    }

    #[test]
    fn a_low_confidence_change_waits_for_repeats() {
        let mut tracker = CounterTracker::new();
        let decoded = |value: i64, confidence: f32| Decoded {
            text: value.to_string(),
            value: Some(value),
            confidence,
        };
        assert_eq!(
            tracker.update(&decoded(36, 0.99)),
            Tracked::Accepted {
                text: "36".to_string(),
                changed: true
            }
        );
        // 35 at 0.6 could be a misread; hold 36 until it repeats.
        assert!(matches!(
            tracker.update(&decoded(35, 0.6)),
            Tracked::Rejected { .. }
        ));
        assert_eq!(tracker.previous(), Some(36));
        for _ in 0..8 {
            assert!(matches!(
                tracker.update(&decoded(35, 0.6)),
                Tracked::Rejected { .. }
            ));
        }
        assert_eq!(
            tracker.update(&decoded(35, 0.6)),
            Tracked::Accepted {
                text: "35".to_string(),
                changed: true
            }
        );
    }

    #[test]
    fn a_washed_out_value_is_not_accepted_by_repetition() {
        let mut tracker = CounterTracker::new();
        let decoded = |value: i64, confidence: f32| Decoded {
            text: value.to_string(),
            value: Some(value),
            confidence,
        };
        tracker.update(&decoded(36, 0.95));
        for _ in 0..6 {
            assert!(matches!(
                tracker.update(&decoded(66, 0.5)),
                Tracked::Rejected { .. }
            ));
        }
        assert_eq!(tracker.previous(), Some(36));
    }

    #[test]
    fn a_large_drop_waits_for_repeats() {
        let mut tracker = CounterTracker::new();
        let decoded = |value: i64| Decoded {
            text: value.to_string(),
            value: Some(value),
            confidence: 0.99,
        };
        tracker.update(&decoded(36));
        // 30 is far below 36: a misread more likely than six flares in a frame.
        assert!(matches!(
            tracker.update(&decoded(30)),
            Tracked::Rejected { .. }
        ));
        assert_eq!(tracker.previous(), Some(36));
        // A small drop is a normal counter step.
        assert!(matches!(
            tracker.update(&decoded(35)),
            Tracked::Accepted { .. }
        ));
    }

    #[test]
    fn losing_a_digit_waits_for_repeats() {
        let mut tracker = CounterTracker::new();
        let decoded = |value: i64| Decoded {
            text: value.to_string(),
            value: Some(value),
            confidence: 0.99,
        };
        tracker.update(&decoded(36));
        assert!(matches!(
            tracker.update(&decoded(3)),
            Tracked::Rejected { .. }
        ));
        assert_eq!(tracker.previous(), Some(36));
    }

    #[test]
    fn non_numeric_readings_pass_through() {
        let mut tracker = CounterTracker::new();
        let decoded = Decoded {
            text: "abc".to_string(),
            value: None,
            confidence: 0.5,
        };
        assert_eq!(
            tracker.update(&decoded),
            Tracked::NotNumeric {
                text: "abc".to_string()
            }
        );
    }

    #[test]
    fn prepare_finds_dark_glyphs_on_a_gradient() {
        let (rgba, width, height) = render(
            "1",
            Style {
                scale: 4,
                ..Style::default()
            },
        );
        let ink = prepare(&rgba, width, height);
        let lit = (0..height)
            .flat_map(|y| (0..width).map(move |x| (x, y)))
            .filter(|&(x, y)| ink.ink(x, y))
            .count();
        assert!(lit > 10, "lit {lit}");
        assert!(lit < (width * height) as usize / 3, "lit {lit}");
    }
}
