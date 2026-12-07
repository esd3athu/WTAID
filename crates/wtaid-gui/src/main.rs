#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

//! wtaid settings window.
//!
//! The GUI is deliberately a separate process from the overlay. It edits
//! `config.json`, writes `window.json` only to reset the position, and starts or
//! stops `wtaid-overlay`; the overlay keeps running after this window closes.
//!
//! There is no IPC: the overlay watches the config file, and both sides see the
//! other through the heartbeat file. That keeps the overlay small and lets the
//! GUI crash without taking the HUD down.

mod app;
mod i18n;

use std::path::PathBuf;

use clap::Parser;
use wtaid_config::Config;

#[derive(Debug, Parser)]
#[command(name = "wtaid", version, about = "WTAID settings")]
struct Args {
    /// Config file to edit. Defaults to the per-user config.
    #[arg(long)]
    config: Option<PathBuf>,
}

fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    wtaid_config::ensure_sounds_dir();

    let config_path = args.config.unwrap_or_else(wtaid_config::config_path);
    let config = Config::load_or_default(&config_path);
    i18n::set_language(config.language);
    if !config_path.exists() {
        config
            .save(&config_path)
            .map_err(|error| anyhow::anyhow!("cannot create {}: {error}", config_path.display()))?;
    }

    app::run(config, config_path)
}
