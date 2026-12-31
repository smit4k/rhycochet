use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use clap::{Args, Parser, Subcommand};
use rhycochet::app;
use rhycochet::audio::Song;
use rhycochet::changes::{Changes, Mod, SPEEDS};
use rhycochet::dance::{Cursor, MAX_CURSORS, Options, Style};
use rhycochet::game::{Game, Profile};
use rhycochet::gpu::Gpu;
use rhycochet::knockout::{MAX_PLAYERS, Ranking, Rule};
use rhycochet::map::Map;
use rhycochet::record::{self, Recording};
use rhycochet::render::{Performance, Scene, Stage};
use rhycochet::replay::{self, Replay, Score};
use rhycochet::saved_recording;
use rhycochet::settings::{Encoder, Quality, RESOLUTIONS, Video};

/// Cursor dance visualiser for Rhythia maps.
#[derive(Parser)]
#[command(name = "rhycochet", version, args_conflicts_with_subcommands = true)]
struct Cli {
    /// A map or replay to select in the launcher, which opens if there is no command
    map: Option<PathBuf>,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Print a map's title, note count and other details
    Info { map: PathBuf },
    /// List your scores in Rhythia, which can be watched with --replay
    Replays {
        /// Only list scores on this map
        map: Option<PathBuf>,
    },
    /// Play a map in a window (Esc to quit, F3 for debug view), with the graphics and audio settings
    /// from the launcher
    Play {
        #[command(flatten)]
        what: What,
        #[command(flatten)]
        changes: ChangeArgs,
        #[command(flatten)]
        look: LookArgs,
    },
    /// Save a video of a map being played, which needs ffmpeg
    Record {
        #[command(flatten)]
        what: What,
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
        changes: ChangeArgs,
        #[command(flatten)]
        look: LookArgs,
    },
}

/// What to play.
#[derive(Args)]
struct What {
    /// Not needed for a replay if the map is in Rhythia's library
    #[arg(required_unless_present = "replays")]
    map: Option<PathBuf>,
    /// Watch a replay file instead of a dance, or one of your scores by its
    /// number in `rhycochet replays`. With more than one of these, or a folder
    /// of them, it is a knockout
    #[arg(
        long = "replay",
        value_name = "FILE OR NUMBER",
        conflicts_with_all = ["speed", "pitch", "mods", "dance", "tag"],
    )]
    replays: Vec<PathBuf>,
    /// When players in a knockout are out, other than when they fail
    #[arg(long, value_enum, default_value_t, requires = "replays")]
    out_after: Rule,
    /// What decides who is doing best in a knockout
    #[arg(long, value_enum, default_value_t, requires = "replays")]
    rank_by: Ranking,
}

impl What {
    fn load(self, part: Changes, options: Options) -> Result<(Map, Performance)> {
        let mut replays = Vec::new();
        for replay in &self.replays {
            let number = replay.to_str().and_then(|number| number.parse().ok());
            if let Some(number) = number {
                replays.push(Replay::load(number)?);
            } else if replay.is_dir() {
                let files = replays_in(replay)?;
                ensure!(
                    !files.is_empty(),
                    "there are no replays in {}",
                    replay.display()
                );
                for file in files {
                    replays.push(Replay::read(&file)?);
                }
            } else {
                replays.push(Replay::read(replay)?);
            }
        }
        let (replays, others) = Replay::on_one_map(replays);
        if others > 0 {
            eprintln!("Left out replays on other maps than the first ({others})");
        }
        ensure!(
            replays.len() <= MAX_PLAYERS,
            "a knockout can have up to {MAX_PLAYERS} players, not {}",
            replays.len()
        );
        let path = match (self.map, replays.first()) {
            (Some(map), _) => map,
            (None, Some(replay)) => replay.map()?,
            (None, None) => bail!("a map is needed"),
        };
        let replays: Vec<_> = replays.into_iter().map(Arc::new).collect();
        let performance = Performance {
            options,
            changes: Replay::shared_changes(&replays, part),
            replays,
            rule: self.out_after,
            ranking: self.rank_by,
        };
        Ok((Map::load(&path)?, performance))
    }
}

/// Sorted by name.
fn replays_in(folder: &Path) -> Result<Vec<PathBuf>> {
    let entries = std::fs::read_dir(folder)
        .with_context(|| format!("could not read {}", folder.display()))?;
    let paths = entries.filter_map(|entry| Some(entry.ok()?.path()));
    let mut files: Vec<_> = paths.filter(|path| replay::is_replay(path)).collect();
    files.sort();
    Ok(files)
}

/// How a map is played other than how it was made.
#[derive(Args)]
struct ChangeArgs {
    /// How fast it is, from 0.5 to 2
    #[arg(long, default_value_t = 1.0, value_parser = parse_speed)]
    speed: f32,
    /// How high the song sounds, from 0.5 to 2. The speed doesn't change this
    #[arg(long, default_value_t = 1.0, value_parser = parse_speed)]
    pitch: f32,
    /// Where in the song to start, such as 1:30 or 90
    #[arg(long, value_name = "TIME", default_value = "0", value_parser = parse_time)]
    start: u32,
    /// Where in the song to end
    #[arg(long, value_name = "TIME", value_parser = parse_time)]
    end: Option<u32>,
    /// Mods to use, with commas in between
    #[arg(long, value_enum, value_delimiter = ',')]
    mods: Vec<Mod>,
}

impl ChangeArgs {
    fn changes(&self) -> Changes {
        Changes {
            speed: self.speed,
            pitch: self.pitch,
            start_ms: self.start,
            end_ms: self.end,
            mods: self.mods.iter().copied().collect(),
        }
    }
}

fn parse_speed(text: &str) -> Result<f32, String> {
    let speed = text.trim_end_matches('x').parse().ok();
    let speed = speed.filter(|speed| SPEEDS.contains(speed));
    speed.ok_or_else(|| "it has to be from 0.5 to 2".to_owned())
}

/// Reads minutes and seconds, or only seconds, as milliseconds.
fn parse_time(text: &str) -> Result<u32, String> {
    let (minutes, seconds) = text.split_once(':').unwrap_or(("0", text));
    let time = minutes.parse::<u32>().ok().zip(seconds.parse::<f64>().ok());
    let time = time.filter(|(_, seconds)| (0.0..1e6).contains(seconds));
    let ms = time.map(|(minutes, seconds)| f64::from(minutes) * 6e4 + seconds * 1e3);
    let ms = ms.filter(|&ms| ms < f64::from(u32::MAX));
    ms.map(|ms| ms.round() as u32)
        .ok_or_else(|| "it has to be like 1:30 or 90".to_owned())
}

/// What a map looks like while it is played.
#[derive(Args)]
struct LookArgs {
    /// Use a Rhythia skin (.rhs) or settings file (.json), instead of the game's defaults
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
    /// How many cursors take turns to play the notes, up to 8
    #[arg(long, value_name = "CURSORS", default_value_t = 1, value_parser = parse_cursors)]
    tag: usize,
    /// How many times to repeat everything in a circle, up to 8
    #[arg(long, value_name = "COPIES", default_value_t = 1, value_parser = parse_cursors)]
    mirror: usize,
}

impl LookArgs {
    fn options(&self) -> Options {
        Options {
            style: self.dance,
            cursor: self.cursor,
            size: self.cursor_size.max(0.0),
            length: self.trail_length.max(0.01),
            tag: self.tag,
            mirror: self.mirror,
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

fn parse_cursors(text: &str) -> Result<usize, String> {
    let count = text.parse().ok();
    let count = count.filter(|count| (1..=MAX_CURSORS).contains(count));
    count.ok_or_else(|| format!("it has to be from 1 to {MAX_CURSORS}"))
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
        Command::Replays { map } => list_replays(map.as_deref()),
        Command::Play {
            what,
            changes,
            look,
        } => {
            let (map, performance) = what.load(changes.changes(), look.options())?;
            app::play(map, performance, look.game()?, !look.no_hud)
        }
        Command::Record {
            what,
            output,
            resolution,
            fps,
            quality,
            encoder,
            changes,
            look,
        } => {
            let (map, performance) = what.load(changes.changes(), look.options())?;
            let changes = performance.changes;
            let saved = saved_recording();
            let video = Video {
                resolution: resolution.unwrap_or(saved.video.resolution),
                fps: fps.unwrap_or(saved.video.fps),
                quality: quality.unwrap_or(saved.video.quality),
                encoder: encoder.unwrap_or(saved.video.encoder),
            };
            let output = output.unwrap_or_else(|| record::output_in(&saved.folder, &map.title));
            ensure!(!output.exists(), "{} already exists", output.display());
            let ffmpeg = saved.ffmpeg.context("ffmpeg is needed to record")?;
            let gpu = Gpu::without_window()?;
            let game = look.game()?;
            let song = Song::decode(map.audio)?;
            let mut stage = Stage::new(
                &map.notes,
                map.title,
                map.star_rating,
                song.duration_ms(),
                game.profile.clone(),
                game.note_colours()?,
                performance,
            );
            changes.check(stage.song_length_ms())?;
            if let Some(mismatch) = stage.mismatch() {
                eprintln!("{mismatch}");
            }
            stage.show_hud = !look.no_hud;
            let song = song.changed(&changes);
            let song = song.with_hits(stage.cues(), &game.sounds(), saved.hit_volume);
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

fn list_replays(map: Option<&Path>) -> Result<()> {
    let mut scores = replay::scores()?;
    if let Some(path) = map {
        let path = std::path::absolute(path)?;
        let id = Map::load(&path)?.id;
        scores.retain(|score| score.is_for(&path, &id));
    }
    if scores.is_empty() {
        println!("There are no scores");
    }
    for score in scores {
        println!("{:>5}  {}", score.id, describe_score(&score));
    }
    Ok(())
}

fn describe_score(score: &Score) -> String {
    let mut text = format!(
        "{}  {:>6.2}%  {:>4} missed  {:.2}x  {}",
        score.played_at, score.accuracy, score.misses, score.speed, score.map.title
    );
    if !score.passed {
        text += " (failed)";
    }
    text
}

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times() {
        assert_eq!(parse_time("90"), Ok(90_000));
        assert_eq!(parse_time("1:30.5"), Ok(90_500));
        for wrong in ["", "1:", "-5", "1:2:3", "nan", "99999999:0"] {
            assert!(parse_time(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn speeds() {
        assert_eq!(parse_speed("1.25x"), Ok(1.25));
        assert!(parse_speed("3").is_err() && parse_speed("nan").is_err());
    }
}
