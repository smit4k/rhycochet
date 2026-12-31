//! The form in the terminal, for choosing a map and how to play it. It starts
//! with what was last chosen, either here or in the launcher.

mod command;
mod maps;
mod options;
mod values;

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread::JoinHandle;
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Padding, Paragraph, Wrap};
use ratatui::{DefaultTerminal, Frame};

use crate::discord::{Discord, Status};
use crate::game::Game;
use crate::gpu::Gpu;
use crate::launcher::saved::Saved;
use crate::launcher::{find_game, saved_recording};
use crate::library::{self, Entry};
use crate::map::Map;
use crate::record::{self, Job, Recording};
use crate::render::Performance;
use crate::ui::theme;
use maps::Maps;
use options::Page;
use values::{Values, describe_length};

/// How often to look for anything that changed other than by pressing a key.
const UPDATE_EVERY: Duration = Duration::from_millis(100);

/// Shows the form until the user quits. The map is selected if there is one.
pub fn run(map: Option<PathBuf>) -> Result<()> {
    let mut form = Form::new();
    if let Some(path) = map {
        form.open(&path)?;
    }
    let result = ratatui::try_init()
        .context("could not use this terminal")
        .and_then(|mut terminal| form.run(&mut terminal));
    ratatui::restore();
    // This stops anything that is still going on.
    let done = form.finish();
    // The form is gone from the terminal now, so this is what is left to copy.
    for line in done {
        println!("{line}");
    }
    result
}

struct Form {
    maps: Maps,
    /// The map that was chosen, if any.
    entry: Option<Entry>,
    values: Values,
    page: Page,
    doing: Option<Doing>,
    note: Option<Note>,
    /// Where the game is, if it had to be asked for.
    game: Option<PathBuf>,
    videos_folder: PathBuf,
    /// `None` if it is turned off, or the window for watching has its own.
    discord: Option<Discord>,
    /// Whether it is turned on in the launcher.
    shows_discord: bool,
    /// The last command that was used.
    command: Option<String>,
    /// The videos that were made.
    videos: Vec<PathBuf>,
}

/// Something to tell the user, until they do something else.
enum Note {
    Good(String),
    Bad(String),
}

/// What is going on instead of choosing.
enum Doing {
    Watching(Player),
    /// Everything that recording needs is being loaded.
    Preparing(JoinHandle<Result<Prepared>>),
    Recording(Box<Job>),
}

struct Prepared {
    recording: Recording,
    title: String,
    gpu: Gpu,
}

impl Form {
    fn new() -> Self {
        let saved = Saved::load();
        Self {
            values: Values::from_saved(&saved),
            videos_folder: saved.videos_folder(),
            maps: Maps::load(saved.opened, saved.maps_folder, saved.selected),
            entry: None,
            page: Page::default(),
            doing: None,
            note: None,
            game: saved.game.filter(|path| path.is_file()),
            discord: None,
            shows_discord: saved.settings.discord,
            command: None,
            videos: Vec::new(),
        }
    }

    fn run(&mut self, terminal: &mut DefaultTerminal) -> Result<()> {
        loop {
            self.update();
            self.update_discord();
            terminal.draw(|frame| self.draw(frame))?;
            let mut wait = UPDATE_EVERY;
            // Pasted text is a lot of keys, which don't each have to be shown.
            while event::poll(wait)? {
                wait = Duration::ZERO;
                if let Event::Key(key) = event::read()?
                    // Windows also says when they are let go of.
                    && key.kind != KeyEventKind::Release
                    && !self.key(key)
                {
                    return Ok(());
                }
            }
        }
    }

    /// Selects a map from a file, which is then in the list.
    fn open(&mut self, path: &Path) -> Result<()> {
        let path = std::path::absolute(path)?;
        let map = Map::load(&path)?;
        let entry = Entry::from_map(&path, &map);
        let mut saved = Saved::load();
        let folder = saved.maps_folder.as_ref();
        let is_listed =
            library::is_in_library(&path) || folder.is_some_and(|folder| path.starts_with(folder));
        if !is_listed {
            saved.add_opened(entry.clone());
            saved.save();
            self.maps.add_opened(entry.clone());
        }
        self.select(entry);
        Ok(())
    }

    fn select(&mut self, entry: Entry) {
        // Going back to the same one keeps everything.
        if self.entry.as_ref().map(|entry| &entry.path) != Some(&entry.path) {
            self.values.reset_map();
        }
        self.entry = Some(entry);
        self.page = Page::default();
        self.note = None;
    }

    /// Saves what was chosen, for the next time and for the launcher. It could
    /// have changed something else in the meantime, so that is read again.
    fn save(&mut self) {
        if let Some(entry) = &self.entry {
            let mut saved = Saved::load();
            self.values.save_to(&mut saved);
            saved.selected = Some(entry.path.clone());
            saved.save();
            self.shows_discord = saved.settings.discord;
        }
    }

    /// What to show on Discord, if anything.
    fn status(&self) -> Option<Status> {
        if !self.shows_discord {
            return None;
        }
        match &self.doing {
            Some(Doing::Watching(_)) => None,
            Some(Doing::Recording(job)) => Some(job.status()),
            Some(Doing::Preparing(_)) | None => Some(Status::ChoosingMap),
        }
    }

    fn update_discord(&mut self) {
        match (self.status(), &mut self.discord) {
            (None, discord) => *discord = None,
            (Some(status), Some(discord)) => discord.show(status),
            (Some(status), discord) => *discord = Some(Discord::new(status)),
        }
    }

    /// Returns whether to go on.
    fn key(&mut self, key: KeyEvent) -> bool {
        if key.code == KeyCode::Char('c') && key.modifiers == KeyModifiers::CONTROL {
            return false;
        }
        if self.doing.is_some() {
            if key.code == KeyCode::Esc {
                // This stops it, and deletes a video that isn't finished.
                self.doing = None;
            }
            return true;
        }
        if matches!(self.note, Some(Note::Bad(_))) {
            self.note = None;
        }
        let result = match &self.entry {
            None => match self.maps.key(key) {
                Some(maps::Action::Quit) => return false,
                Some(maps::Action::Select(entry)) => {
                    self.select(entry);
                    Ok(())
                }
                Some(maps::Action::Open(path)) => {
                    self.open(&path).map_err(|error| format!("{error:#}"))
                }
                None => Ok(()),
            },
            Some(entry) => {
                let (entry, name) = (entry.clone(), self.default_name());
                let action = self.page.key(key, &mut self.values, &name, entry.length_ms);
                action.and_then(|action| {
                    let result = match action {
                        Some(options::Action::Back) => {
                            self.save();
                            self.entry = None;
                            self.note = None;
                            Ok(())
                        }
                        Some(options::Action::Watch) => self.watch(&entry),
                        Some(options::Action::Record) => self.record(&entry),
                        None => Ok(()),
                    };
                    result.map_err(|error| format!("{error:#}"))
                })
            }
        };
        if let Err(error) = result {
            self.note = Some(Note::Bad(error));
        }
        true
    }

    /// Plays the map in a window. That is another process, as there can only
    /// ever be one event loop for windows in each.
    fn watch(&mut self, entry: &Entry) -> Result<()> {
        self.note = None;
        self.save();
        let arguments = command::play(&entry.path, &self.values, self.game.as_deref());
        self.command = Some(command::line(&arguments));
        let program = std::env::current_exe().context("could not find rhycochet")?;
        let mut command = Command::new(program);
        command.args(arguments);
        self.doing = Some(Doing::Watching(Player::start(command)?));
        Ok(())
    }

    fn record(&mut self, entry: &Entry) -> Result<()> {
        self.note = None;
        self.save();
        let output = self.values.output_path(&self.videos_folder, &entry.title);
        ensure!(!output.exists(), "{} already exists", output.display());
        let mut saved = saved_recording();
        let ffmpeg = saved.ffmpeg.take();
        let ffmpeg = ffmpeg.context(
            "ffmpeg is needed to record. Put ffmpeg.exe next to rhycochet.exe, or in your PATH",
        )?;
        let game = self.game.as_deref();
        let arguments = command::record(&entry.path, &self.values, game, &output);
        self.command = Some(command::line(&arguments));
        let (path, values, game) = (entry.path.clone(), self.values.clone(), self.game.clone());
        self.doing = Some(Doing::Preparing(std::thread::spawn(move || {
            let map = Map::load(&path)?;
            let title = map.title.clone();
            let game = Game {
                files: find_game(game.as_deref())?,
                profile: values.look.profile()?,
            };
            let performance = Performance {
                options: values.dance,
                changes: values.changes,
                replays: Vec::new(),
                rule: Default::default(),
                ranking: Default::default(),
            };
            let gpu = Gpu::without_window()?;
            let (scene, song) =
                record::prepare(&gpu, map, performance, &game, values.show_hud, &saved)?;
            let recording = Recording {
                scene,
                song,
                video: values.video,
                ffmpeg,
                output,
            };
            Ok(Prepared {
                recording,
                title,
                gpu,
            })
        })));
        Ok(())
    }

    /// Notices when something has finished.
    fn update(&mut self) {
        self.maps.update();
        self.doing = match self.doing.take() {
            Some(Doing::Watching(mut player)) => match player.result() {
                None => Some(Doing::Watching(player)),
                Some(result) => {
                    self.note = result.err().map(Note::Bad);
                    None
                }
            },
            Some(Doing::Preparing(thread)) if thread.is_finished() => {
                let prepared = thread.join();
                let prepared = prepared.unwrap_or_else(|_| {
                    Err(anyhow::anyhow!(
                        "something went wrong while loading the map"
                    ))
                });
                match prepared {
                    Ok(prepared) => {
                        let Prepared {
                            recording,
                            title,
                            gpu,
                        } = prepared;
                        let job = Job::start(recording, title, gpu);
                        Some(Doing::Recording(Box::new(job)))
                    }
                    Err(error) => {
                        self.note = Some(Note::Bad(format!("{error:#}")));
                        None
                    }
                }
            }
            Some(Doing::Recording(mut job)) => match job.result() {
                None => Some(Doing::Recording(job)),
                Some(result) => {
                    self.note = match result {
                        Ok(true) => {
                            self.videos.push(job.output.clone());
                            Some(Note::Good(format!("Saved {}", job.output.display())))
                        }
                        Ok(false) => None,
                        Err(error) => Some(Note::Bad(format!("{error:#}"))),
                    };
                    None
                }
            },
            doing => doing,
        };
    }

    /// Returns what to leave in the terminal.
    fn finish(mut self) -> Vec<String> {
        self.doing = None;
        self.save();
        let videos = self.videos.iter();
        let videos = videos.map(|path| format!("Saved {}", path.display()));
        videos.chain(self.command.take()).collect()
    }

    /// What the video is called if nothing else is chosen.
    fn default_name(&self) -> String {
        let title = self.entry.as_ref().map_or("", |entry| &entry.title);
        let path = record::output_in(&self.videos_folder, title);
        let name = path.file_name().unwrap_or_default();
        name.to_string_lossy().into_owned()
    }

    fn draw(&mut self, frame: &mut Frame) {
        let note = self.note.as_ref().map(|note| match note {
            Note::Good(text) => wrapped(text).green(),
            Note::Bad(text) => wrapped(text).red(),
        });
        let width = frame.area().width;
        let note_height = note.as_ref().map_or(0, |note| height_of(note, width) + 1);
        let [_, header, _, body, note_area, _, footer] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Fill(1),
            Constraint::Length(note_height.min(6)),
            Constraint::Length(1),
            Constraint::Length(1),
        ])
        .areas(frame.area());
        frame.render_widget(self.header(), header);
        if let Some(note) = note {
            let [_, area] =
                Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(note_area);
            frame.render_widget(note, area);
        }
        let hints = match (&self.doing, &self.entry) {
            (Some(Doing::Watching(_)), _) => "Esc close the window",
            (Some(_), _) => "Esc cancel",
            (None, None) => self.maps.hints(),
            (None, Some(_)) => self.page.hints(),
        };
        frame.render_widget(Line::from(format!("  {hints}")).dim(), footer);

        if self.doing.is_some() {
            self.draw_doing(frame, body);
        } else if self.entry.is_some() {
            self.draw_options(frame, body);
        } else {
            self.maps.draw(frame, body);
        }
    }

    fn header(&self) -> Line<'static> {
        let Some(entry) = &self.entry else {
            return Line::from("  rhycochet").bold();
        };
        let mut spans = vec![
            Span::raw(format!("  {}", entry.title)).bold(),
            Span::raw("   "),
            Span::raw(entry.difficulty_name.clone()).fg(difficulty_colour(entry.difficulty)),
        ];
        if let Some(stars) = entry.star_rating {
            spans.push(Span::raw(format!("   {stars:.2} ★")));
        }
        let length = describe_length(&self.values.changes, entry.length_ms);
        spans.push(Span::raw(format!("   {length}")).dim());
        Line::from(spans)
    }

    fn draw_options(&mut self, frame: &mut Frame, area: Rect) {
        let Some(entry) = &self.entry else {
            return;
        };
        let game = self.game.as_deref();
        let arguments = if self.page.is_video() {
            let output = self.values.output_path(&self.videos_folder, &entry.title);
            command::record(&entry.path, &self.values, game, &output)
        } else {
            command::play(&entry.path, &self.values, game)
        };
        let command = wrapped(&command::line(&arguments)).dim();
        // The options matter more if there isn't much room.
        let height = height_of(&command, area.width) + 1;
        let height = if area.height >= height + 12 {
            height
        } else {
            0
        };
        let [page, command_area] =
            Layout::vertical([Constraint::Fill(1), Constraint::Length(height)]).areas(area);
        let name = self.default_name();
        self.page.draw(frame, page, &self.values, &name);
        if height > 0 {
            let [_, area] =
                Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(command_area);
            frame.render_widget(command, area);
        }
    }

    fn draw_doing(&self, frame: &mut Frame, area: Rect) {
        let text = match &self.doing {
            Some(Doing::Watching(_)) => "Playing in its own window".to_owned(),
            Some(Doing::Preparing(_)) => "Loading the map…".to_owned(),
            Some(Doing::Recording(job)) => {
                let width = usize::from(area.width).saturating_sub(4);
                format!("{}\n\n{}", job.describe(width), job.output.display())
            }
            None => return,
        };
        frame.render_widget(wrapped(&text), area);
    }
}

/// `rhycochet play`, which is stopped if this is dropped.
struct Player {
    child: Child,
    /// What it says went wrong. Taken when it has ended.
    messages: Option<JoinHandle<String>>,
}

impl Player {
    fn start(mut command: Command) -> Result<Self> {
        let mut child = command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .context("could not start playing")?;
        let stderr = child.stderr.take();
        let messages = std::thread::spawn(move || {
            let mut bytes = Vec::new();
            if let Some(mut stderr) = stderr {
                let _ = stderr.read_to_end(&mut bytes);
            }
            String::from_utf8_lossy(&bytes).into_owned()
        });
        Ok(Self {
            child,
            messages: Some(messages),
        })
    }

    /// Once it has ended, returns what went wrong if anything did.
    fn result(&mut self) -> Option<Result<(), String>> {
        let status = match self.child.try_wait() {
            Ok(status) => status?,
            Err(error) => return Some(Err(error.to_string())),
        };
        let messages = self.messages.take().and_then(|thread| thread.join().ok());
        let messages = messages.unwrap_or_default();
        Some(if status.success() {
            Ok(())
        } else {
            Err(describe_error(&messages))
        })
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        // These do nothing if it has ended.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Puts what `main` prints when it fails on one line.
fn describe_error(messages: &str) -> String {
    let error = messages.rsplit_once("Error: ");
    let error = error.map_or(messages, |(_, error)| error);
    let error = error.split("Stack backtrace:").next().unwrap_or_default();
    let lines = error.lines().map(str::trim);
    let lines = lines.filter(|line| !line.is_empty() && *line != "Caused by:");
    let lines: Vec<_> = lines
        .map(|line| match line.split_once(": ") {
            // They are numbered if there are several.
            Some((number, rest)) if number.parse::<u32>().is_ok() => rest,
            _ => line,
        })
        .collect();
    if lines.is_empty() {
        "it stopped without saying why".to_owned()
    } else {
        lines.join(": ")
    }
}

/// The letter that a key types, if it isn't a shortcut.
fn typed(key: KeyEvent) -> Option<char> {
    let is_down = |modifier| key.modifiers.contains(modifier);
    // Alt Gr is both of these, and types letters on some keyboards.
    let is_shortcut = is_down(KeyModifiers::CONTROL) != is_down(KeyModifiers::ALT);
    match key.code {
        KeyCode::Char(letter) if !is_shortcut => Some(letter),
        _ => None,
    }
}

/// Text that is being typed. If there isn't enough room then only the end of it
/// is shown, as that is where typing goes.
fn caret(text: &str, width: usize) -> [Span<'static>; 2] {
    let mut start = 0;
    while Span::raw(&text[start..]).width() >= width.max(1) {
        let Some(letter) = text[start..].chars().next() else {
            break;
        };
        start += letter.len_utf8();
    }
    [
        Span::raw(text[start..].to_owned()),
        Span::raw(" ").reversed(),
    ]
}

/// Text that lines up with everything else, however many lines it takes.
fn wrapped(text: &str) -> Paragraph<'static> {
    Paragraph::new(text.to_owned())
        .wrap(Wrap { trim: false })
        .block(Block::new().padding(Padding::horizontal(2)))
}

/// How many lines [`wrapped`] text takes, which can't tell how much of the width
/// is left empty.
fn height_of(text: &Paragraph, width: u16) -> u16 {
    text.line_count(width.saturating_sub(4)) as u16
}

fn difficulty_colour(level: u8) -> Color {
    let [r, g, b, _] = theme::difficulty(level)
        .to_array()
        .map(|part| (part * 255.0).round() as u8);
    Color::Rgb(r, g, b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_are_on_one_line() {
        let one = "Error: could not read a.sspm\n\nCaused by:\n    not found (os error 2)\n";
        assert_eq!(
            describe_error(one),
            "could not read a.sspm: not found (os error 2)"
        );
        let several = "A warning\nError: a\n\nCaused by:\n    0: b\n    1: c\n";
        assert_eq!(describe_error(several), "a: b: c");
        assert_eq!(describe_error(""), "it stopped without saying why");
    }

    #[test]
    fn long_text_shows_its_end() {
        let shown = |text, width| caret(text, width)[0].content.clone().into_owned();
        assert_eq!(shown("abc", 10), "abc");
        assert_eq!(shown("abcdef", 4), "def");
        assert_eq!(shown("日本語", 5), "本語");
        assert_eq!(shown("abc", 0), "");
    }

    #[test]
    fn wrapped_text_is_never_cut_off() {
        let text = "one two three four five six seven";
        for width in 9..50 {
            let paragraph = wrapped(text);
            let area = Rect::new(0, 0, width, height_of(&paragraph, width));
            let mut buffer = ratatui::buffer::Buffer::empty(area);
            ratatui::widgets::Widget::render(paragraph, area, &mut buffer);
            let shown: String = buffer.content().iter().map(|cell| cell.symbol()).collect();
            let shown: Vec<_> = shown.split_whitespace().collect();
            assert_eq!(shown.join(" "), text, "{width}");
        }
    }

    #[test]
    fn shortcuts_type_nothing() {
        let key = |modifiers| KeyEvent::new(KeyCode::Char('q'), modifiers);
        assert_eq!(typed(key(KeyModifiers::SHIFT)), Some('q'));
        assert_eq!(typed(key(KeyModifiers::CONTROL)), None);
        assert_eq!(
            typed(key(KeyModifiers::CONTROL | KeyModifiers::ALT)),
            Some('q')
        );
    }
}
