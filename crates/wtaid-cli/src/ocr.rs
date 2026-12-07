//! Capture a window region and recognize its text.

use std::path::PathBuf;

use anyhow::{Context, Result};
use wtaid_ocr::{Region, analyze, parse_languages};

#[derive(Debug, clap::Args)]
pub struct Args {
    /// Case-insensitive substring of the game window title.
    #[arg(long, default_value = "War Thunder")]
    window: String,

    /// Region inside the window: x,y,width,height in physical pixels.
    #[arg(long, value_name = "X,Y,W,H")]
    region: Option<String>,

    /// OCR language tags, comma-separated, e.g. ru-RU or ru,en. Default: every
    /// installed language.
    #[arg(long, value_name = "TAGS")]
    lang: Option<String>,

    /// List installed OCR languages and exit.
    #[arg(long)]
    languages: bool,

    /// Save the cropped region as a PNG for debugging.
    #[arg(long)]
    out: Option<PathBuf>,

    /// Save every preprocessing variant as a PNG into this directory.
    #[arg(long, value_name = "DIR")]
    dump_variants: Option<PathBuf>,

    /// Show every attempt with its score, language and variant.
    #[arg(long)]
    verbose: bool,
}

pub fn run(args: &Args) -> Result<()> {
    if args.languages {
        for language in wtaid_ocr::languages()? {
            println!("{language}");
        }
        return Ok(());
    }

    if !wtaid_ocr::available() {
        anyhow::bail!("OCR is Windows-only in this build");
    }

    let region_text = args
        .region
        .as_deref()
        .context("--region x,y,width,height is required unless --languages is used")?;
    let region = Region::parse(region_text).with_context(|| {
        format!("region must be x,y,width,height in physical pixels, got {region_text:?}")
    })?;

    let languages = args
        .lang
        .as_deref()
        .map(parse_languages)
        .unwrap_or_default();
    let analysis = analyze(
        &args.window,
        region,
        &languages,
        args.dump_variants.as_deref(),
    )?;
    let preview = &analysis.preview;

    if let Some(path) = &args.out {
        preview.save_png(path)?;
        eprintln!(
            "saved {} ({}x{})",
            path.display(),
            preview.width,
            preview.height
        );
    }
    if let Some(dir) = &args.dump_variants {
        eprintln!(
            "saved {} variants into {}",
            analysis.variants.len(),
            dir.display()
        );
    }

    if args.verbose {
        print_candidates(&analysis, usize::MAX);
    }

    if preview.text.is_empty() {
        eprintln!(
            "no text recognised ({}x{}); tried {} engines x {} variants",
            preview.width,
            preview.height,
            analysis.engines.len(),
            analysis.variants.len(),
        );
        print_candidates(&analysis, 8);
        eprintln!(
            "try --lang ru-RU, --languages, --dump-variants DIR, a larger region \
             or a higher game resolution"
        );
    } else {
        println!("{}", preview.text);
    }
    Ok(())
}

fn print_candidates(analysis: &wtaid_ocr::Analysis, limit: usize) {
    for candidate in analysis.candidates.iter().take(limit) {
        let text = candidate.text.replace('\n', " | ");
        eprintln!(
            "  {:>4}  {:<8} {:<18} {}",
            candidate.score,
            candidate.language.as_deref().unwrap_or("?"),
            candidate.variant,
            text
        );
    }
}
