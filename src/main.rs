use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use clap::{Args, Parser, Subcommand};
use rhycochet::app;
use rhycochet::audio::Song;
use rhycochet::dance::{Cursor, Options, Style};
use rhycochet::game::{Game, Profile};
use rhycochet::gpu::Gpu;
use rhycochet::map::Map;
use rhycochet::record::{self, Recording};
use rhycochet::render::{Scene, Stage};
use rhycochet::saved_recording;
use rhycochet::settings::{Encoder, Quality, RESOLUTIONS, Video};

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
        #[command(flatten)]
        look: LookArgs,
    },
    /// Save a video of a map being played, which needs ffmpeg
    Record {
        map: PathBuf,
        /// Where to save it, instead of in the folder from the launcher
        #[arg(short, long, value_name = "FILE")]
        output: Option<PathBuf>,
        /// How many pixels high it is: 720, 1080, 1440 or 2160
        #[arg(long, value_name = "HEIGHT", value_parser = parse_resolution)]
        resolution: Option<[u32; 2]>,
        /// Frames per second
        #[arg(long, value_parser = clap::value_parser!(u32).range(1..=480))]
        fps: Option<u32>,
        #[arg(long, value_enum)]
        quality: Option<Quality>,
        #[arg(long, value_enum)]
        encoder: Option<Encoder>,
        #[command(flatten)]
        look: LookArgs,
    },
}

/// What a map looks like while it is played.
#[derive(Args)]
struct LookArgs {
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
}

impl LookArgs {
    fn options(&self) -> Options {
        Options {
            style: self.dance,
            cursor: self.cursor,
            size: self.cursor_size.max(0.0),
            length: self.trail_length.max(0.01),
        }
    }

    fn game(&self) -> Result<Game> {
        let profile = match &self.config {
            Some(path) => Profile::load(path)?,
            None if self.my_config => Profile::current()?,
            None => Profile::default(),
        };
        if !profile.unsupported.is_empty() {
            eprintln!(
                "These settings don't look like they do in Rhythia yet: {}",
                profile.unsupported.join(", ")
            );
        }
        Game::load(self.game.as_deref(), profile)
    }
}

fn parse_resolution(height: &str) -> Result<[u32; 2], String> {
    let mut all = RESOLUTIONS.into_iter();
    let found = all.find(|[_, h]| h.to_string() == height.trim_end_matches('p'));
    found.ok_or_else(|| "it has to be 720, 1080, 1440 or 2160".to_owned())
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let Some(command) = cli.command else {
        hide_own_console();
        return app::launch(cli.map);
    };
    match command {
        Command::Info { map } => info(&map),
        Command::Play { map, look } => {
            let map = Map::load(&map)?;
            app::play(map, look.options(), look.game()?, !look.no_hud)
        }
        Command::Record {
            map,
            output,
            resolution,
            fps,
            quality,
            encoder,
            look,
        } => {
            let saved = saved_recording();
            let video = Video {
                resolution: resolution.unwrap_or(saved.video.resolution),
                fps: fps.unwrap_or(saved.video.fps),
                quality: quality.unwrap_or(saved.video.quality),
                encoder: encoder.unwrap_or(saved.video.encoder),
            };
            let map = Map::load(&map)?;
            let output = output.unwrap_or_else(|| record::output_in(&saved.folder, &map.title));
            ensure!(!output.exists(), "{} already exists", output.display());
            let ffmpeg = saved.ffmpeg.context("ffmpeg is needed to record")?;
            let gpu = Gpu::without_window()?;
            let game = look.game()?;
            let song = Song::decode(map.audio)?;
            let mut stage = Stage::new(
                map.notes,
                map.title,
                song.duration_ms(),
                game.profile.clone(),
                game.note_colours()?,
                look.options(),
            );
            stage.show_hud = !look.no_hud;
            let scene = Scene {
                renderer: gpu.renderer(&game, saved.samples)?,
                stage,
            };
            let recording = Recording {
                scene,
                song,
                video,
                ffmpeg,
                output: output.clone(),
            };
            record_with_progress(recording, &gpu)?;
            println!("Saved {}", output.display());
            Ok(())
        }
    }
}

fn record_with_progress(recording: Recording, gpu: &Gpu) -> Result<()> {
    let progress = recording.progress();
    let start = Instant::now();
    std::thread::scope(|scope| {
        let thread = scope.spawn(|| recording.run(gpu, &progress));
        while !thread.is_finished() {
            let done = progress.done.load(Ordering::Relaxed);
            let fps = f64::from(done) / start.elapsed().as_secs_f64();
            let percent = done * 100 / progress.frames.max(1);
            eprint!("\r{percent}% ({fps:.0} FPS)  ");
            std::thread::sleep(Duration::from_millis(100));
        }
        eprintln!();
        thread.join().unwrap_or_else(|_| bail!("recording crashed"))
    })?;
    Ok(())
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
