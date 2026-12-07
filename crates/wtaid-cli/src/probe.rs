//! One-shot fetch of the live endpoints.

use anyhow::{Context, Result};
use wtaid_telemetry::http::{DEFAULT_BASE_URL, DEFAULT_TIMEOUT, HttpSource};
use wtaid_telemetry::{FlightState, Indicators};

use crate::print;

#[derive(Debug, clap::Args)]
pub struct Args {
    /// Base URL of the local game server.
    #[arg(long, default_value = DEFAULT_BASE_URL)]
    url: String,

    /// Print the raw response bodies instead of field tables.
    #[arg(long)]
    raw: bool,

    /// Print the parsed payloads as normalised JSON.
    #[arg(long)]
    json: bool,

    /// Only fetch `/indicators`.
    #[arg(long)]
    no_state: bool,

    /// Request timeout in milliseconds.
    #[arg(long, default_value_t = DEFAULT_TIMEOUT.as_millis() as u64)]
    timeout_ms: u64,
}

pub fn run(args: &Args) -> Result<()> {
    let timeout = std::time::Duration::from_millis(args.timeout_ms);
    let source = if args.no_state {
        HttpSource::new(&args.url, timeout)
    } else {
        HttpSource::with_state(&args.url, timeout)
    };

    let body = source
        .fetch()
        .with_context(|| format!("cannot reach the game at {}", args.url))?;

    let state_body = source
        .state_url()
        .and_then(|url| source.fetch_url(url).ok());

    if args.raw {
        println!("{body}");
        if let Some(state) = &state_body {
            println!("{state}");
        }
        return Ok(());
    }

    let indicators = Indicators::parse(&body).context("the game returned something unparseable")?;
    let state = state_body
        .as_deref()
        .map(FlightState::parse)
        .transpose()
        .context("the game returned an unparseable /state body")?;

    if args.json {
        println!("{}", serde_json::to_string_pretty(&indicators.as_json())?);
        if let Some(state) = &state {
            println!("{}", serde_json::to_string_pretty(&state.raw().as_json())?);
        }
        return Ok(());
    }

    println!(
        "/indicators {} fields, {} bytes, valid={}, type={}, army={}",
        indicators.len(),
        indicators.bytes(),
        indicators.valid(),
        indicators.aircraft_type().unwrap_or("-"),
        indicators.army().unwrap_or("-"),
    );

    if let Some(state) = &state {
        println!(
            "/state      {} fields, {} bytes, valid={}",
            state.len(),
            state.bytes(),
            state.valid()
        );
        println!();
        print_state_summary(state);
    }

    if !indicators.valid() {
        println!();
        println!("The game is running but there is no aircraft telemetry right now");
        println!("(hangar, loading screen, tank battle or spectator). Fields below");
        println!("are whatever the server still reports.");
    }

    println!();
    print::field_table(&indicators);

    if let Some(state) = &state {
        println!();
        println!("/state fields");
        println!();
        print::field_table(state.raw());
    }

    Ok(())
}

fn print_state_summary(state: &FlightState) {
    let number = |value: Option<f64>, unit: &str| match value {
        Some(value) => format!("{value:>8.2} {unit}"),
        None => format!("{:>8} {unit}", "-"),
    };

    println!("  true airspeed   {}", number(state.tas_kmh(), "km/h"));
    println!("  indicated       {}", number(state.ias_kmh(), "km/h"));
    println!("  mach            {}", number(state.mach(), ""));
    println!("  altitude        {}", number(state.altitude_m(), "m"));
    println!("  load factor     {}", number(state.load_factor(), "g"));
    println!(
        "  vertical speed  {}",
        number(state.vertical_speed_mps(), "m/s")
    );
    println!(
        "  fuel            {} of {} kg",
        number(state.fuel_kg(), "").trim(),
        number(state.fuel_capacity_kg(), "").trim()
    );
    println!(
        "  flaps {}% | gear {}% | airbrake {}%",
        state
            .flaps_percent()
            .map_or_else(|| "-".to_string(), |v| format!("{v:.0}")),
        state
            .gear_percent()
            .map_or_else(|| "-".to_string(), |v| format!("{v:.0}")),
        state
            .airbrake_percent()
            .map_or_else(|| "-".to_string(), |v| format!("{v:.0}")),
    );

    for engine in state.engines() {
        println!(
            "  engine {}        throttle {}% | rpm {} | thrust {} kgf | oil {} C",
            engine.index,
            engine
                .throttle_percent
                .map_or_else(|| "-".to_string(), |v| format!("{v:.0}")),
            engine
                .rpm
                .map_or_else(|| "-".to_string(), |v| format!("{v:.0}")),
            engine
                .thrust_kg
                .map_or_else(|| "-".to_string(), |v| format!("{v:.0}")),
            engine
                .oil_temperature_c
                .map_or_else(|| "-".to_string(), |v| format!("{v:.0}")),
        );
    }
}
