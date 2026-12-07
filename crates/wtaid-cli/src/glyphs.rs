//! Calibrated glyph templates: read HUD numbers without OCR.
//!
//! Calibrate once from the game window, then read the same digits every frame.
//! See `docs/glyphs.md`.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use wtaid_glyphs::{
    Anchor, CounterTracker, Rect, TemplateSet, Tracked, ValueArea, decode_number, prepare,
    prepare_color,
};
use wtaid_ocr::{Frame, Region};

#[derive(Debug, clap::Args)]
pub struct Args {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, clap::Subcommand)]
enum Command {
    /// Cut templates out of the game window (Windows only).
    Calibrate(Calibrate),
    /// Read one capture with saved templates (Windows only).
    Read(Read),
    /// Read repeatedly and track a counter (Windows only).
    Watch(Watch),
    /// List calibrated template sets.
    List,
    /// Calibrate and inspect label anchors.
    Anchor(AnchorArgs),
}

#[derive(Debug, clap::Args)]
struct AnchorArgs {
    #[command(subcommand)]
    command: AnchorCommand,
}

#[derive(Debug, clap::Subcommand)]
enum AnchorCommand {
    /// Cut a label template and remember where its value sits.
    Calibrate(AnchorCalibrate),
    /// List calibrated anchors.
    List,
}

#[derive(Debug, clap::Args)]
struct AnchorCalibrate {
    /// Case-insensitive substring of the game window title.
    #[arg(long, default_value = "War Thunder")]
    window: String,

    /// Read a PNG instead of capturing the window.
    #[arg(long, value_name = "PNG")]
    image: Option<PathBuf>,

    /// Region around the label only, e.g. "ЛТЦ БКО".
    #[arg(long, value_name = "X,Y,W,H")]
    label_region: String,

    /// Region around the digits to the right of the label.
    #[arg(long, value_name = "X,Y,W,H")]
    value_region: String,

    /// Anchor name, also the digit template set to read with.
    #[arg(long, default_value = "digits")]
    name: String,

    /// Anchor file; defaults to the config directory.
    #[arg(long)]
    path: Option<PathBuf>,

    /// Save the label crop as a PNG.
    #[arg(long)]
    out: Option<PathBuf>,
}

#[derive(Debug, clap::Args)]
pub(crate) struct Source {
    /// Case-insensitive substring of the game window title.
    #[arg(long, default_value = "War Thunder")]
    window: String,

    /// Region inside the window: x,y,width,height in physical pixels.
    #[arg(long, value_name = "X,Y,W,H")]
    region: Option<String>,

    /// Read a PNG instead of capturing the window (offline calibration).
    #[arg(long, value_name = "PNG")]
    image: Option<PathBuf>,
}

impl Source {
    pub(crate) fn frame(&self) -> Result<Frame> {
        if let Some(path) = &self.image {
            let frame =
                Frame::from_png(path).with_context(|| format!("reading {}", path.display()))?;
            return match self.region.as_deref() {
                Some(text) => {
                    let region = Region::parse(text).with_context(|| {
                        format!("region must be x,y,width,height, got {text:?}")
                    })?;
                    crop(
                        &frame,
                        Rect {
                            x: region.x,
                            y: region.y,
                            width: region.width,
                            height: region.height,
                        },
                    )
                    .context("the region does not fit the image")
                }
                None => Ok(frame),
            };
        }
        if !wtaid_ocr::available() {
            anyhow::bail!("window capture is Windows-only in this build; pass --image PNG");
        }
        let text = self
            .region
            .as_deref()
            .context("--region x,y,width,height is required unless --image is used")?;
        let region = Region::parse(text).with_context(|| {
            format!("region must be x,y,width,height in physical pixels, got {text:?}")
        })?;
        wtaid_ocr::capture(&self.window, region)
            .with_context(|| format!("capturing {region:?} from {:?}", self.window))
    }
}

#[derive(Debug, clap::Args)]
struct Calibrate {
    #[command(flatten)]
    source: Source,

    /// What the region says, e.g. 36. Whitespace is ignored.
    #[arg(long)]
    text: String,

    /// Template set name, e.g. flare.
    #[arg(long, default_value = "digits")]
    name: String,

    /// Template file; defaults to the config directory.
    #[arg(long)]
    path: Option<PathBuf>,

    /// Replace the whole set instead of merging the new glyphs into it.
    #[arg(long)]
    replace: bool,

    /// Save the captured region as a PNG.
    #[arg(long)]
    out: Option<PathBuf>,
}

#[derive(Debug, clap::Args)]
struct Read {
    #[command(flatten)]
    source: Source,

    /// Template set name.
    #[arg(long, default_value = "digits")]
    name: String,

    /// Template file; defaults to the config directory.
    #[arg(long)]
    path: Option<PathBuf>,

    /// Find the digits by this label anchor instead of a fixed region.
    #[arg(long, value_name = "NAME")]
    anchor: Option<String>,

    /// Minimum label correlation; below it the frame is skipped.
    #[arg(long, default_value_t = 0.45)]
    anchor_min_score: f32,

    /// Previous counter value, to resolve ambiguous digits.
    #[arg(long)]
    previous: Option<i64>,

    /// Show every glyph with its score and alternatives.
    #[arg(long)]
    verbose: bool,

    /// Save the captured region as a PNG.
    #[arg(long)]
    out: Option<PathBuf>,
}

#[derive(Debug, clap::Args)]
struct Watch {
    #[command(flatten)]
    source: Source,

    /// Template set name.
    #[arg(long, default_value = "digits")]
    name: String,

    /// Template file; defaults to the config directory.
    #[arg(long)]
    path: Option<PathBuf>,

    /// How many captures to take.
    #[arg(long, default_value_t = 20)]
    count: u32,

    /// Delay between captures in milliseconds.
    #[arg(long, default_value_t = 500)]
    interval_ms: u64,

    /// Accept a rise of up to this much; 0 rejects every rise.
    #[arg(long, default_value_t = 0)]
    allow_rise: i64,

    /// Below this match score a change is ignored until it repeats.
    #[arg(long, default_value_t = 0.75)]
    min_score: f32,

    /// Find the digits by this label anchor instead of a fixed region.
    #[arg(long, value_name = "NAME")]
    anchor: Option<String>,

    /// Minimum label correlation; below it the frame is skipped.
    #[arg(long, default_value_t = 0.45)]
    anchor_min_score: f32,

    /// Save the first capture as a PNG.
    #[arg(long)]
    out: Option<PathBuf>,

    /// Save frames whose reading looks wrong into this directory.
    #[arg(long, value_name = "DIR")]
    out_dir: Option<PathBuf>,
}

pub fn run(args: &Args) -> Result<()> {
    match &args.command {
        Command::Calibrate(args) => calibrate(args),
        Command::Read(args) => read(args),
        Command::Watch(args) => watch(args),
        Command::List => list(),
        Command::Anchor(args) => anchor(args),
    }
}

fn anchor(args: &AnchorArgs) -> Result<()> {
    match &args.command {
        AnchorCommand::Calibrate(args) => anchor_calibrate(args),
        AnchorCommand::List => anchor_list(),
    }
}

fn anchor_calibrate(args: &AnchorCalibrate) -> Result<()> {
    let label = parse_region(&args.label_region, "--label-region")?;
    let value = parse_region(&args.value_region, "--value-region")?;
    let frame = if let Some(path) = &args.image {
        Frame::from_png(path).with_context(|| format!("reading {}", path.display()))?
    } else {
        if !wtaid_ocr::available() {
            anyhow::bail!("window capture is Windows-only in this build; pass --image PNG");
        }
        let region = Region {
            x: label.x,
            y: label.y,
            width: label.width,
            height: label.height,
        };
        wtaid_ocr::capture(&args.window, region)
            .with_context(|| format!("capturing {region:?} from {:?}", args.window))?
    };
    let label_frame = if args.image.is_some() {
        crop(&frame, label).context("the label region does not fit the image")?
    } else {
        frame
    };
    if let Some(path) = &args.out {
        label_frame.save_png(path)?;
        eprintln!("saved {}", path.display());
    }
    let anchor = Anchor::calibrate(
        &args.name,
        &label_frame.rgba,
        label_frame.width,
        label_frame.height,
        ValueArea {
            dx: value.x as i32 - label.x as i32,
            dy: value.y as i32 - label.y as i32,
            width: value.width,
            height: value.height,
        },
    )
    .with_context(|| {
        format!(
            "calibrating a label from a {}x{} region",
            label_frame.width, label_frame.height
        )
    })?;
    let path = anchor_path(args.path.as_deref(), &args.name);
    anchor.save(&path)?;
    println!(
        "calibrated label {}x{} (offset {:+},{:+}, value {}x{}) into {}",
        anchor.label_width,
        anchor.label_height,
        anchor.value_dx,
        anchor.value_dy,
        anchor.value_width,
        anchor.value_height,
        path.display()
    );
    Ok(())
}

fn anchor_list() -> Result<()> {
    let directory = wtaid_config::glyphs_dir();
    let entries = match std::fs::read_dir(&directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            println!("no anchors in {}", directory.display());
            return Ok(());
        }
        Err(error) => return Err(error.into()),
    };
    let mut names: Vec<String> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            name.strip_suffix(".anchor.json").map(str::to_string)
        })
        .collect();
    names.sort();
    if names.is_empty() {
        println!("no anchors in {}", directory.display());
    }
    for name in names {
        println!("{name}");
    }
    Ok(())
}

fn parse_region(text: &str, flag: &str) -> Result<Rect> {
    let region = Region::parse(text)
        .with_context(|| format!("{flag} must be x,y,width,height, got {text:?}"))?;
    Ok(Rect {
        x: region.x,
        y: region.y,
        width: region.width,
        height: region.height,
    })
}

pub(crate) fn crop(frame: &Frame, rect: Rect) -> Option<Frame> {
    if rect.width == 0
        || rect.height == 0
        || rect.x + rect.width > frame.width
        || rect.y + rect.height > frame.height
    {
        return None;
    }
    let mut rgba = Vec::with_capacity((rect.width * rect.height * 4) as usize);
    for y in rect.y..rect.y + rect.height {
        let start = ((y * frame.width + rect.x) * 4) as usize;
        let end = start + rect.width as usize * 4;
        rgba.extend_from_slice(&frame.rgba[start..end]);
    }
    Some(Frame {
        region: Region {
            x: rect.x,
            y: rect.y,
            width: rect.width,
            height: rect.height,
        },
        width: rect.width,
        height: rect.height,
        rgba,
    })
}

fn anchor_path(path: Option<&Path>, name: &str) -> PathBuf {
    path.map_or_else(|| wtaid_config::anchor_path(name), Path::to_path_buf)
}

pub(crate) fn load_anchor(name: &str) -> Result<Anchor> {
    let path = wtaid_config::anchor_path(name);
    Anchor::load(&path).with_context(|| {
        format!(
            "loading the anchor from {} (run `wtaid glyphs anchor calibrate --name {name}` first)",
            path.display()
        )
    })
}

fn calibrate(args: &Calibrate) -> Result<()> {
    let frame = args.source.frame()?;
    if let Some(path) = &args.out {
        frame.save_png(path)?;
        eprintln!("saved {}", path.display());
    }
    let set = TemplateSet::calibrate(
        &args.name,
        &frame.rgba,
        frame.width,
        frame.height,
        &args.text,
    )
    .with_context(|| {
        format!(
            "calibrating {:?} from a {}x{} region",
            args.text, frame.width, frame.height
        )
    })?;
    let path = template_path(args.path.as_deref(), &args.name);
    let set = if args.replace {
        set
    } else {
        match TemplateSet::load(&path) {
            Ok(mut existing) => {
                existing.merge(&set);
                existing
            }
            Err(_) => set,
        }
    };
    set.save(&path)?;
    let characters: String = set.characters().into_iter().collect();
    println!(
        "calibrated {} glyph(s) [{characters}] into {}",
        set.templates.len(),
        path.display()
    );
    Ok(())
}

fn read(args: &Read) -> Result<()> {
    let set = load_set(args.path.as_deref(), &args.name)?;
    let search = args.source.frame()?;
    let (frame, label_at) = match &args.anchor {
        Some(name) => {
            let anchor = load_anchor(name)?;
            let hit = anchor.search(&search.rgba, search.width, search.height);
            if hit.score < args.anchor_min_score {
                anyhow::bail!(
                    "label {name:?} not found (best {:.2} at {},{} scale {:.2}); is it inside --region?",
                    hit.score,
                    hit.x,
                    hit.y,
                    hit.scale
                );
            }
            let rect = anchor.value_rect_at(hit.x, hit.y, hit.scale);
            let frame = crop(&search, rect)
                .with_context(|| format!("value area {rect:?} is outside --region; widen it"))?;
            (frame, Some(hit))
        }
        None => (search, None),
    };
    if let Some(hit) = label_at {
        if args.verbose {
            eprintln!(
                "label found at {},{} scale {:.2} score {:.2}",
                hit.x, hit.y, hit.scale, hit.score
            );
        }
    }
    if let Some(path) = &args.out {
        save_debug(&frame, path)?;
    }
    let reading = set.read(&frame.rgba, frame.width, frame.height)?;
    let line = reading
        .first_line()
        .context("the region has no glyphs; check --region")?;
    let decoded = decode_number(line, args.previous);
    if args.verbose {
        for glyph in &line.glyphs {
            let alternatives: Vec<String> = glyph
                .alternatives
                .iter()
                .map(|(ch, score)| format!("{ch}:{score:.2}"))
                .collect();
            eprintln!(
                "  {:?} score={:.2} at {}x{} {}x{} alternatives [{}]",
                glyph.ch,
                glyph.score,
                glyph.rect.x,
                glyph.rect.y,
                glyph.rect.width,
                glyph.rect.height,
                alternatives.join(", ")
            );
        }
        eprintln!("confidence {:.2}", decoded.confidence);
    }
    println!("{}", decoded.text);
    Ok(())
}

fn watch(args: &Watch) -> Result<()> {
    let set = load_set(args.path.as_deref(), &args.name)?;
    let anchor = args.anchor.as_deref().map(load_anchor).transpose()?;
    let mut tracker = CounterTracker::allow_rise(args.allow_rise).with_min_score(args.min_score);
    let interval = Duration::from_millis(args.interval_ms.max(50));
    if let Some(dir) = &args.out_dir {
        let dir = dir
            .canonicalize()
            .unwrap_or_else(|_| std::env::current_dir().unwrap_or_default().join(dir));
        std::fs::create_dir_all(&dir)?;
        eprintln!("saving bad frames to {}", dir.display());
    }
    let started = Instant::now();
    let mut failures = 0_u32;
    for index in 0..args.count {
        if index > 0 {
            std::thread::sleep(interval);
        }
        let search = args.source.frame()?;
        let (frame, label_at) = match &anchor {
            Some(anchor) => {
                let hit = anchor.search(&search.rgba, search.width, search.height);
                if hit.score < args.anchor_min_score {
                    println!(
                        "[{:>3}] label not found (best {:.2} at {},{} scale {:.2})",
                        index + 1,
                        hit.score,
                        hit.x,
                        hit.y,
                        hit.scale
                    );
                    if let Some(dir) = &args.out_dir {
                        save_debug(&search, &dir.join(format!("label-{:03}.png", index + 1)))?;
                    }
                    continue;
                }
                let rect = anchor.value_rect_at(hit.x, hit.y, hit.scale);
                let Some(frame) = crop(&search, rect) else {
                    println!("[{:>3}] value area outside the region", index + 1);
                    continue;
                };
                (frame, Some(hit))
            }
            None => (search, None),
        };
        if index == 0 {
            if let Some(path) = &args.out {
                save_debug(&frame, path)?;
            }
        }
        let reading = match set.read(&frame.rgba, frame.width, frame.height) {
            Ok(reading) => reading,
            Err(error) => {
                println!("[{:>3}] {error}", index + 1);
                continue;
            }
        };
        let Some(line) = reading.first_line() else {
            println!("[{:>3}] no glyphs", index + 1);
            continue;
        };
        let decoded = decode_number(line, tracker.previous());
        let outcome = tracker.update(&decoded);
        if let Some(dir) = &args.out_dir {
            if failures < 20 && (decoded.confidence < 0.7 || decoded.text.contains('?')) {
                failures += 1;
                save_debug(&frame, &dir.join(format!("fail-{:03}.png", index + 1)))?;
            }
        }
        let label_text = label_at.map_or_else(String::new, |hit| {
            format!(" label=+{}+{}+x{:.2}", hit.x, hit.y, hit.scale)
        });
        println!(
            "[{:>3}] {:>8} {:>9} score={:.2} region={}x{}+{}+{}{} t={:.1}s",
            index + 1,
            decoded.text,
            label(&outcome),
            decoded.confidence,
            frame.width,
            frame.height,
            frame.region.x,
            frame.region.y,
            label_text,
            started.elapsed().as_secs_f32()
        );
    }
    Ok(())
}

fn label(tracked: &Tracked) -> &'static str {
    match tracked {
        Tracked::Accepted { changed: true, .. } => "accepted",
        Tracked::Accepted { changed: false, .. } => "same",
        Tracked::Rejected { .. } => "rejected",
        Tracked::NotNumeric { .. } => "text",
    }
}

fn list() -> Result<()> {
    let directory = wtaid_config::glyphs_dir();
    let entries = match std::fs::read_dir(&directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            println!("no template sets in {}", directory.display());
            return Ok(());
        }
        Err(error) => return Err(error.into()),
    };
    let mut names: Vec<String> = entries
        .filter_map(Result::ok)
        .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "json"))
        .filter_map(|entry| {
            entry
                .path()
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
        })
        .collect();
    names.sort();
    if names.is_empty() {
        println!("no template sets in {}", directory.display());
    }
    for name in names {
        println!("{name}");
    }
    Ok(())
}

/// Save the raw crop and the ink mask the reader actually sees.
fn save_debug(frame: &Frame, out: &Path) -> Result<()> {
    if let Some(parent) = out.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    frame.save_png(out)?;
    let ink = prepare(&frame.rgba, frame.width, frame.height);
    let mask = Frame {
        region: frame.region,
        width: ink.width(),
        height: ink.height(),
        rgba: ink.to_rgba(),
    };
    let colour = prepare_color(&frame.rgba, frame.width, frame.height);
    let colour_mask = Frame {
        region: frame.region,
        width: colour.width(),
        height: colour.height(),
        rgba: colour.to_rgba(),
    };
    let mask_path = ink_path(out, "ink");
    let colour_path = ink_path(out, "colour");
    mask.save_png(&mask_path)?;
    colour_mask.save_png(&colour_path)?;
    eprintln!(
        "saved {}, {} and {}",
        out.display(),
        mask_path.display(),
        colour_path.display()
    );
    Ok(())
}

fn ink_path(out: &Path, suffix: &str) -> PathBuf {
    let stem = out.file_stem().map_or_else(
        || "ink".to_string(),
        |stem| stem.to_string_lossy().into_owned(),
    );
    out.with_file_name(format!("{stem}.{suffix}.png"))
}

fn template_path(path: Option<&Path>, name: &str) -> PathBuf {
    path.map_or_else(|| wtaid_config::glyph_path(name), Path::to_path_buf)
}

pub(crate) fn load_set(path: Option<&Path>, name: &str) -> Result<TemplateSet> {
    let path = template_path(path, name);
    TemplateSet::load(&path).with_context(|| {
        format!(
            "loading templates from {} (run `wtaid glyphs calibrate --name {name}` first)",
            path.display()
        )
    })
}
