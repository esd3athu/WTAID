#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
// The overlay is a Windows program, and the lite build has no text indicators.
// Elsewhere the host types only keep the HUD code building and testing, and
// the bitmap and focus helpers the in-game picker uses have no caller.
#![cfg_attr(any(not(windows), not(feature = "text")), allow(dead_code))]

//! wtaid overlay entry point.
//!
//! Normally started by the settings window, which passes `--config`. It can
//! also be run by hand:
//!
//! ```console
//! $ wtaid-overlay                  # config.json, live game
//! $ wtaid-overlay sortie2.jsonl    # replay a recording
//! $ wtaid-overlay --interactive    # clickable window, for setup
//! ```

mod app;
mod host;
#[cfg(feature = "text")]
mod pick;
#[cfg(feature = "text")]
mod text;
mod ui;

use std::path::PathBuf;

use clap::Parser;
use wtaid_config::{Config, HEARTBEAT_STALE, heartbeat_is_fresh, heartbeat_path};
use wtaid_hud::{Canvas, Profile};
use wtaid_telemetry::http::DEFAULT_TIMEOUT;
use wtaid_telemetry::{HttpSource, PollConfig, Poller, ReplaySource, TelemetrySource};

#[derive(Debug, Parser)]
#[command(
    name = "wtaid-overlay",
    version,
    about = "Always-on-top HUD overlay for War Thunder"
)]
struct Args {
    /// Recording to replay. Live telemetry from the game when omitted.
    file: Option<PathBuf>,

    /// Replay speed, where 1.0 is real time.
    #[arg(long, default_value_t = 1.0)]
    speed: f64,

    /// Override the configured game URL (handy under WSL).
    #[arg(long)]
    url: Option<String>,

    /// Let the mouse interact with the window (disables click-through).
    #[arg(long)]
    interactive: bool,

    /// Config file to read and watch. Defaults to the per-user config.
    #[arg(long)]
    config: Option<PathBuf>,

    /// Start even if another overlay is heartbeat-fresh.
    #[arg(long)]
    force: bool,
}

fn main() -> anyhow::Result<()> {
    let args = Args::parse();

    wtaid_config::ensure_sounds_dir();

    let config_path = args
        .config
        .clone()
        .unwrap_or_else(wtaid_config::config_path);
    let mut config = Config::load_or_default(&config_path);
    if let Some(url) = args.url {
        config.telemetry.url = url;
        config.sanitise();
    }
    if !config_path.exists() {
        config
            .save(&config_path)
            .map_err(|error| anyhow::anyhow!("cannot create {}: {error}", config_path.display()))?;
    }

    let heartbeat = heartbeat_path();
    if !args.force && heartbeat_is_fresh(&heartbeat, HEARTBEAT_STALE) {
        anyhow::bail!(
            "another wtaid overlay is already running ({}); pass --force to start anyway",
            heartbeat.display()
        );
    }

    let profile_path = wtaid_config::profile_path(&config.overlay.profile);
    let mut profile = Profile::load_or_default(&profile_path);
    if !profile_path.exists() {
        profile.canvas = Canvas::primary_monitor();
        profile.sanitise();
        profile.save(&profile_path).map_err(|error| {
            anyhow::anyhow!("cannot create {}: {error}", profile_path.display())
        })?;
    }

    let source: Box<dyn TelemetrySource> = match &args.file {
        Some(path) => Box::new(
            ReplaySource::open(path)
                .map_err(|error| anyhow::anyhow!("cannot open {}: {error}", path.display()))?
                .with_speed(args.speed),
        ),
        None => Box::new(HttpSource::with_state(
            &config.telemetry.url,
            DEFAULT_TIMEOUT,
        )),
    };

    let poller = Poller::spawn(source, PollConfig::from_rate_hz(config.telemetry.poll_hz));
    app::run(
        config,
        config_path,
        profile,
        profile_path,
        app::Launch {
            interactive: args.interactive,
            watch_game: args.file.is_none(),
        },
        poller,
    )
}
