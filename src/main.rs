use std::path::{Path, PathBuf};

use anyhow::Result;
use clap::{Parser, Subcommand};
use rhycochet::app;
use rhycochet::dance::{Cursor, Options, Style};
use rhycochet::game::{Game, Profile};
use rhycochet::map::Map;

/// Cursor dance visualiser for Rhythia maps.
#[derive(Parser)]
#[command(name = "rhycochet", version, args_conflicts_with_subcommands = true)]
struct Cli {
    /// A map to select in the launcher, which opens if there is no command
    map: Option<PathBuf>,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Print a map's title, note count and other details
    Info { map: PathBuf },
    /// Play a map in a window (Esc to quit), with the graphics and audio settings
    /// from the launcher
    Play {
        map: PathBuf,
        /// Use a Rhythia settings file, instead of the game's defaults
        #[arg(long, value_name = "FILE")]
        config: Option<PathBuf>,
        /// Use the settings currently selected in your copy of Rhythia
        #[arg(long, conflicts_with = "config")]
        my_config: bool,
        /// Where rhythia.exe is, if it can't be found automatically
        #[arg(long, value_name = "FILE")]
        game: Option<PathBuf>,
        /// Only show the playfield, without what is around it
        #[arg(long)]
        no_hud: bool,
        /// How to move from note to note
        #[arg(long, value_enum, default_value_t)]
        dance: Style,
        /// How the cursor and its trail look
        #[arg(long, value_enum, default_value_t)]
        cursor: Cursor,
        /// How big the cursor is, unless it is the game's
        #[arg(long, value_name = "SIZE", default_value_t = Options::default().size)]
        cursor_size: f32,
        /// How long the trail is compared to normal, unless it is the game's
        #[arg(long, value_name = "SCALE", default_value_t = Options::default().length)]
        trail_length: f32,
    },
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let Some(command) = cli.command else {
        hide_own_console();
        return app::launch(cli.map);
    };
    match command {
        Command::Info { map } => info(&map),
        Command::Play {
            map,
            config,
            my_config,
            game,
            no_hud,
            dance,
            cursor,
            cursor_size,
            trail_length,
        } => {
            let map = Map::load(&map)?;
            let options = Options {
                style: dance,
                cursor,
                size: cursor_size.max(0.0),
                length: trail_length.max(0.01),
            };
            let profile = match config {
                Some(path) => Profile::load(&path)?,
                None if my_config => Profile::current()?,
                None => Profile::default(),
            };
            if !profile.unsupported.is_empty() {
                eprintln!(
                    "These settings don't look like they do in Rhythia yet: {}",
                    profile.unsupported.join(", ")
                );
            }
            let game = Game::load(game.as_deref(), profile)?;
            app::play(map, options, game, !no_hud)
        }
    }
}

/// Windows opens a console for us when we are started from outside of one, such
/// as by opening the program in Explorer. The launcher has no use for it.
#[cfg(windows)]
fn hide_own_console() {
    unsafe extern "system" {
        fn GetConsoleProcessList(processes: *mut u32, length: u32) -> u32;
        fn FreeConsole() -> i32;
    }
    let mut processes = [0; 2];
    // SAFETY: the list has room for as many as we say.
    unsafe {
        // If nothing else uses it then it is ours.
        if GetConsoleProcessList(processes.as_mut_ptr(), 2) == 1 {
            FreeConsole();
        }
    }
}

#[cfg(not(windows))]
fn hide_own_console() {}

fn info(path: &Path) -> Result<()> {
    let map = Map::load(path)?;
    let audio = match &map.audio {
        Some(bytes) => format!("{}, {} KiB", audio_format(bytes), bytes.len() / 1024),
        None => "none".to_owned(),
    };
    let last_ms = map.notes.last().map_or(0, |n| n.time_ms);

    println!("Title:       {}", map.title);
    println!("Mappers:     {}", map.mappers.join(", "));
    println!("Difficulty:  {}", map.difficulty_name);
    println!("Notes:       {}", map.notes.len());
    println!(
        "Last note:   {}:{:02}.{:03}",
        last_ms / 60_000,
        last_ms / 1000 % 60,
        last_ms % 1000
    );
    println!("Audio:       {audio}");
    Ok(())
}

fn audio_format(bytes: &[u8]) -> &'static str {
    match bytes {
        [b'O', b'g', b'g', b'S', ..] => "OGG",
        [b'I', b'D', b'3', ..] => "MP3",
        // Bare MPEG frame sync, for MP3s without an ID3 tag.
        [0xFF, b, ..] if b & 0xE0 == 0xE0 => "MP3",
        [b'R', b'I', b'F', b'F', ..] => "WAV",
        _ => "unknown format",
    }
}
