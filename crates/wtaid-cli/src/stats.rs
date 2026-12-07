//! Field inventory of a recording.
//!
//! Answers the question that shows up after every game patch: what did the
//! server start or stop sending, and did any unit change? Runs on a recording,
//! so it works without the game.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Instant;

use anyhow::{Context, Result};
use serde_json::Value;
use wtaid_telemetry::{Field, Poll, ReplaySource, TelemetrySource};

use crate::print::format_value;

#[derive(Debug, clap::Args)]
pub struct Args {
    /// Recording to inspect.
    file: PathBuf,
}

#[derive(Debug, Default)]
struct FieldStats {
    seen: u64,
    numeric: u64,
    sum: f64,
    min: Option<f64>,
    max: Option<f64>,
    kind: &'static str,
    sample: String,
}

impl FieldStats {
    fn observe(&mut self, field: &Field) {
        self.seen += 1;
        self.kind = match &field.value {
            Value::Number(_) => "num",
            Value::String(_) => "str",
            Value::Bool(_) => "bool",
            Value::Null => "null",
            Value::Array(_) => "array",
            Value::Object(_) => "object",
        };

        match field.number() {
            Some(number) => {
                self.numeric += 1;
                self.sum += number;
                self.min = Some(self.min.map_or(number, |min| min.min(number)));
                self.max = Some(self.max.map_or(number, |max| max.max(number)));
            }
            None => {
                if self.sample.is_empty() {
                    self.sample = format_value(&field.value);
                }
            }
        }
    }

    fn mean(&self) -> f64 {
        if self.numeric == 0 {
            0.0
        } else {
            self.sum / self.numeric as f64
        }
    }
}

pub fn run(args: &Args) -> Result<()> {
    let started = Instant::now();
    let source = ReplaySource::open(&args.file)
        .with_context(|| format!("cannot open the recording {}", args.file.display()))?;

    let header = source.header().cloned();
    let total = source.len();
    let mut source = source.instant();

    let mut stats: BTreeMap<String, FieldStats> = BTreeMap::new();
    let mut state_stats: BTreeMap<String, FieldStats> = BTreeMap::new();
    let mut frames = 0_u64;
    let mut valid = 0_u64;
    let mut state_frames = 0_u64;
    let mut first_ms = None;
    let mut last_ms = 0_u64;

    while let Poll::Data(snapshot) = source
        .poll()
        .with_context(|| format!("cannot read {}", args.file.display()))?
    {
        frames += 1;
        first_ms.get_or_insert(snapshot.fetched_at_ms);
        last_ms = snapshot.fetched_at_ms;

        if let Ok(indicators) = snapshot.indicators() {
            if indicators.valid() {
                valid += 1;
            }
            for (name, field) in indicators.iter() {
                stats.entry(name.to_string()).or_default().observe(field);
            }
        }

        if let Some(Ok(state)) = snapshot.flight_state() {
            state_frames += 1;
            for (name, field) in state.iter() {
                state_stats
                    .entry(name.to_string())
                    .or_default()
                    .observe(field);
            }
        }
    }

    if frames == 0 {
        anyhow::bail!("the recording contains no frames");
    }

    let span_seconds = first_ms.map_or(0.0, |first| last_ms.saturating_sub(first) as f64 / 1000.0);
    let rate = if span_seconds > 0.0 {
        frames as f64 / span_seconds
    } else {
        0.0
    };

    println!("file       {}", args.file.display());
    if let Some(header) = &header {
        println!(
            "header     schema {} | app {} | source {} | {}",
            header.schema, header.app, header.source, header.endpoint
        );
        if let Some(state_endpoint) = &header.state_endpoint {
            println!("state      {state_endpoint}");
        }
    }
    println!(
        "frames     {frames} of {total} | {span_seconds:.1}s | {rate:.2} Hz | valid {valid} ({:.0}%)",
        valid as f64 / frames as f64 * 100.0
    );
    println!(
        "state      {state_frames} frame(s) with /state ({:.0}%)",
        state_frames as f64 / frames as f64 * 100.0
    );
    println!();

    print_table("indicators", &stats, frames);

    if !state_stats.is_empty() {
        println!();
        print_table("state", &state_stats, state_frames);
    }

    eprintln!("scanned in {:.2}s", started.elapsed().as_secs_f64());

    Ok(())
}

fn print_table(label: &str, stats: &BTreeMap<String, FieldStats>, frames: u64) {
    println!("{label} fields {}", stats.len());
    println!();

    let name_width = stats.keys().map(String::len).max().unwrap_or(5).max(5);
    println!(
        "{:<name_width$}  {:<5}  {:>6}  {:>12}  {:>12}  {:>12}  sample",
        "field", "type", "count", "min", "max", "mean"
    );
    println!("{}", "-".repeat(name_width + 55));

    for (name, stat) in stats {
        // A field that is not present in every frame means the schema is
        // conditional: it appears when the aircraft has that instrument.
        let marker = if stat.seen < frames { "*" } else { " " };

        if stat.numeric == stat.seen {
            println!(
                "{:<name_width$}  {:<5}  {:>6}  {:>12.3}  {:>12.3}  {:>12.3}{marker} ",
                name,
                stat.kind,
                stat.seen,
                stat.min.unwrap_or_default(),
                stat.max.unwrap_or_default(),
                stat.mean()
            );
        } else {
            println!(
                "{:<name_width$}  {:<5}  {:>6}  {:>12}  {:>12}  {:>12}{marker} {}",
                name, stat.kind, stat.seen, "-", "-", "-", stat.sample
            );
        }
    }

    let partial: Vec<&str> = stats
        .iter()
        .filter(|(_, stat)| stat.seen < frames)
        .map(|(name, _)| name.as_str())
        .collect();
    if !partial.is_empty() {
        println!();
        println!("* present in only some frames: {}", partial.join(", "));
    }
}
