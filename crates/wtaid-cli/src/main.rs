//! `wtaid` — telemetry tooling for War Thunder.
//!
//! These commands talk to the game, show what it reports, record it, and can
//! OCR a region of the game window. The settings window and the overlay are
//! separate binaries (`WTAID.exe` and `wtaid-overlay.exe`).

mod capture;
mod glyphs;
mod neural;
mod ocr;
mod print;
mod probe;
mod replay;
mod stats;
mod window;

use std::process::ExitCode;

use clap::{Parser, Subcommand};

#[derive(Debug, Parser)]
#[command(
    name = "wtaid-tools",
    version,
    about = "Telemetry tooling and HUD for War Thunder",
    long_about = None
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Fetch /indicators once and print the parsed payload.
    Probe(probe::Args),
    /// Poll /indicators and record every response into a JSONL file.
    Capture(capture::Args),
    /// Replay a JSONL recording as if it were a live source.
    Replay(replay::Args),
    /// Summarise the fields of a recording (units, ranges, coverage).
    Stats(stats::Args),
    /// Capture a window region and recognise its text (Windows only).
    Ocr(ocr::Args),
    /// Calibrate and read HUD numbers with glyph templates (Windows only).
    Glyphs(glyphs::Args),
    /// List top-level windows and whether the overlay would hide (Windows only).
    Window(window::Args),
    /// Read a region with a local neural OCR model (ocrs).
    Neural(neural::Args),
}

fn main() -> ExitCode {
    let cli = Cli::parse();

    let result = match cli.command {
        Command::Probe(args) => probe::run(&args),
        Command::Capture(args) => capture::run(&args),
        Command::Replay(args) => replay::run(&args),
        Command::Stats(args) => stats::run(&args),
        Command::Ocr(args) => ocr::run(&args),
        Command::Glyphs(args) => glyphs::run(&args),
        Command::Window(args) => window::run(&args),
        Command::Neural(args) => neural::run(&args),
    };

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error:#}");
            ExitCode::FAILURE
        }
    }
}
