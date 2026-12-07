//! List top-level windows and what the overlay does with them.

use anyhow::Result;
use wtaid_game::{GAME_WINDOW_TITLE, WindowInfo, is_active, state, windows};

#[derive(Debug, clap::Args)]
pub struct Args {
    /// Only show windows whose title or process contains this text.
    #[arg(long)]
    filter: Option<String>,
}

pub fn run(args: &Args) -> Result<()> {
    if !cfg!(windows) {
        anyhow::bail!("window state is Windows-only in this build");
    }
    let mut list: Vec<WindowInfo> = windows();
    list.sort_by_key(|window| std::cmp::Reverse(window.area));
    let filter = args.filter.as_deref().map(str::to_lowercase);
    let mut shown = 0;
    for window in &list {
        if let Some(filter) = &filter {
            if !window.title.to_lowercase().contains(filter) && !window.process.contains(filter) {
                continue;
            }
        }
        shown += 1;
        println!(
            "{:<9} {:>10}  {:<20} {}",
            if window.minimized {
                "свёрнуто"
            } else {
                "показано"
            },
            window.area,
            window.process,
            window.title
        );
    }
    if shown == 0 {
        println!("нет подходящих окон");
    }
    println!();
    match state() {
        Some(game) => {
            println!(
                "игра: свёрнута = {}, в фокусе = {}",
                game.minimized, game.foreground
            );
            match is_active() {
                Some(true) => println!("оверлей должен быть виден"),
                Some(false) => println!("оверлей должен быть скрыт"),
                None => println!("игра исчезла между запросами"),
            }
        }
        None => println!(
            "игра: окно {GAME_WINDOW_TITLE:?} или процесс aces.exe не найдены — оверлей не меняется"
        ),
    }
    Ok(())
}
