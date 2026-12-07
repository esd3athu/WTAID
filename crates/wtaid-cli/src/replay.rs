//! Replay a recording through the live pipeline.
//!
//! Replay goes through the same [`Poller`] as the live source on purpose: if a
//! feature works here, it works during a flight.

use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result};
use wtaid_telemetry::{Event, PollConfig, Poller, ReplaySource};

use crate::print::{self, DEFAULT_FIELDS, DEFAULT_STATE_FIELDS, Table};

#[derive(Debug, clap::Args)]
pub struct Args {
    /// Recording to play back.
    file: PathBuf,

    /// Playback speed, where 1.0 is real time.
    #[arg(long, default_value_t = 1.0)]
    speed: f64,

    /// Ignore timestamps and replay as fast as possible.
    #[arg(long)]
    instant: bool,

    /// Comma separated fields to show.
    #[arg(long, value_delimiter = ',')]
    fields: Option<Vec<String>>,

    /// Show the `/state` payload instead: TAS, IAS, load factor, flaps, engines.
    #[arg(long)]
    state: bool,
}

pub fn run(args: &Args) -> Result<()> {
    let source = ReplaySource::open(&args.file)
        .with_context(|| format!("cannot open the recording {}", args.file.display()))?;

    let header = source.header().cloned();
    let frames = source.len();

    let source = if args.instant {
        source.instant()
    } else {
        source.with_speed(args.speed)
    };

    match &header {
        Some(header) => eprintln!(
            "replaying {} frame(s) from {} ({}, schema {})",
            frames,
            args.file.display(),
            header.source,
            header.schema,
        ),
        None => eprintln!("replaying {} frame(s) from {}", frames, args.file.display()),
    }

    if frames == 0 {
        anyhow::bail!("the recording contains no frames");
    }

    // The source does its own pacing; adding the poller interval on top would
    // slow real-time playback down twice.
    let config = PollConfig {
        interval: Duration::ZERO,
        max_backoff: Duration::ZERO,
    };
    let poller = Poller::spawn(source, config);

    let defaults = if args.state {
        DEFAULT_STATE_FIELDS
    } else {
        DEFAULT_FIELDS
    };
    let fields: Vec<String> = args.fields.as_ref().map_or_else(
        || defaults.iter().map(|name| (*name).to_string()).collect(),
        |fields| {
            fields
                .iter()
                .map(|field| print::normalise_field_name(field))
                .collect()
        },
    );
    let table = Table::new(&fields);
    let mut header_printed = false;

    let origin_ms = header.map_or(0, |header| header.started_at_ms);
    let mut printed = 0_u64;
    let mut missing_state = 0_u64;

    while let Some(event) = poller.recv() {
        match event {
            Event::Snapshot(snapshot) => {
                let payload = if args.state {
                    match snapshot.flight_state() {
                        Some(Ok(state)) => state.raw().clone(),
                        Some(Err(_)) => continue,
                        None => {
                            missing_state += 1;
                            continue;
                        }
                    }
                } else {
                    let Ok(indicators) = snapshot.indicators() else {
                        continue;
                    };
                    indicators
                };
                let seconds = snapshot.fetched_at_ms.saturating_sub(origin_ms) as f64 / 1000.0;
                if !header_printed {
                    println!("{}", table.header());
                    header_printed = true;
                }
                println!("{}", table.row(snapshot.seq, seconds, &payload));
                printed += 1;
            }
            Event::Error { message, .. } => eprintln!("warning: {message}"),
            Event::Exhausted => break,
        }
    }

    if args.state && printed == 0 && missing_state > 0 {
        anyhow::bail!(
            "the recording has no /state body ({missing_state} frame(s) lacked it)\n\
             record again without --no-state to get TAS, IAS and load factor"
        );
    }
    if missing_state > 0 && printed > 0 {
        eprintln!("warning: {missing_state} frame(s) had no /state body");
    }

    eprintln!("printed {printed} frame(s)");

    Ok(())
}
