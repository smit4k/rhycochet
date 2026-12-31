//! The window for choosing what to play. The selected map is shown playing in
//! the look that has been chosen, along with its song.

mod options;
mod panel;
pub(crate) mod saved;
mod text_box;
mod view;
mod widgets;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Sender, channel};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use glam::Vec2;
use winit::event_loop::EventLoopProxy;
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::window::Window;

use crate::app::Display;
use crate::audio::{Preview, Song, Sounds};
use crate::changes::Changes;
use crate::dance::{Options, Style};
use crate::discord::Status;
use crate::game::{Game, GameFiles, Profile};
use crate::judge::Cue;
use crate::knockout::{MAX_PLAYERS, Ranking, Rule};
use crate::library::{self, Entry};
use crate::map::Map;
use crate::record::{self, Job, Recording};
use crate::render::renderer::Renderer;
use crate::render::{Performance, Scene, Stage};
use crate::replay::{self, Replay, Score};
use crate::settings::{Settings, Video};
use crate::ui::theme::BACKGROUND;
use crate::ui::{Rect, Ui};
use options::Tip;
use panel::Tab;
use saved::Saved;
use text_box::{Move, TextBox};
pub use view::title;
use widgets::{Grab, Handle, Scroll};

/// What the launcher was last set to.
pub fn saved_settings() -> Settings {
    Saved::load().settings
}

/// What recording needs to know that the launcher was last set to.
pub struct SavedRecording {
    pub video: Video,
    pub samples: u32,
    pub hit_volume: f32,
    pub folder: PathBuf,
    /// `None` if it couldn't be found.
    pub ffmpeg: Option<PathBuf>,
}

pub fn saved_recording() -> SavedRecording {
    let saved = Saved::load();
    SavedRecording {
        video: saved.settings.video,
        samples: saved.settings.graphics.samples,
        hit_volume: saved.settings.audio.hit_volume,
        folder: saved.videos_folder(),
        ffmpeg: saved.ffmpeg(),
    }
}

/// Something that was being done in the background is finished.
pub enum Message {
    Decoded(PathBuf, Box<Result<Song>>),
    /// What will be heard of a map has been made.
    Mixed(PathBuf, Box<Mixed>),
    Picked(Pick, PathBuf),
    /// Maps or replays to open.
    Opened(Vec<PathBuf>),
    /// The maps in a folder.
    Listed(PathBuf, Vec<Entry>),
}

/// Everything that decides what is heard of a map's song.
#[derive(Clone)]
struct Mix {
    changes: Changes,
    cues: Arc<[Cue]>,
    sounds: Arc<Sounds>,
    hit_volume: f32,
}

impl PartialEq for Mix {
    fn eq(&self, other: &Self) -> bool {
        self.changes == other.changes
            && self.hit_volume == other.hit_volume
            && Arc::ptr_eq(&self.sounds, &other.sounds)
            && self.cues == other.cues
    }
}

pub struct Mixed {
    mix: Mix,
    /// Without any hits, as they change more often and are quicker to add.
    changed: Song,
    song: Song,
}

/// What a file is being picked for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pick {
    Map,
    Settings,
    Game,
    MapsFolder,
    VideosFolder,
    Ffmpeg,
}

/// Where the game settings to use come from.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Look {
    /// The game's defaults.
    #[default]
    Stock,
    /// What is selected in the game.
    Current,
    File(PathBuf),
}

impl Look {
    pub fn profile(&self) -> Result<Profile> {
        match self {
            Self::Stock => Ok(Profile::default()),
            Self::Current => Profile::current(),
            Self::File(path) => Profile::load(path),
        }
    }
}

/// What the user did in a frame.
#[derive(Clone, Debug, PartialEq)]
enum Action {
    Select(PathBuf),
    Pick(Pick),
    SetLook(Look),
    ToggleHud,
    SetDance(Options),
    /// Stops watching a replay, if there is one.
    Dance(Style),
    /// Watches the last replays again, or else the newest.
    ShowReplays,
    Watch(Watching),
    /// Adds a replay to those being shown, or takes it away.
    ToggleReplay(Watching),
    SetRule(Rule),
    SetRanking(Ranking),
    SetChanges(Changes),
    SetSettings(Settings),
    RemoveMapsFolder,
    ResetVideosFolder,
    CancelRecording,
    ShowRecorded,
    DismissRecorded,
    /// Shows another part of the song.
    Seek(f64),
    Play(Mode),
}

/// What to do with the selected map.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Mode {
    /// Play it in this window.
    Watch,
    /// Save it as a video.
    Record,
}

/// A list of choices, one of which can be open.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Menu {
    Style,
    Cursor,
    Look,
}

/// Where the replay being shown is from.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Watching {
    /// By its number.
    Score(i64),
    /// By its place in [`Selected::opened`].
    Opened(usize),
}

/// The map being shown.
struct Selected {
    entry: Entry,
    map: Map,
    /// `None` until it has been decoded.
    song: Option<Song>,
    /// How the song will be played.
    mixed: Option<Mixed>,
    /// What is being made at the moment, which stops if this is dropped.
    mixing: Option<(Mix, Arc<()>)>,
    /// The player's own, newest first.
    scores: Vec<Score>,
    /// From files.
    opened: Vec<Arc<Replay>>,
    /// Those to show instead of a dance. More than one is a knockout.
    watched: Vec<(Watching, Arc<Replay>)>,
    /// Those that were shown before going back to a dance.
    last_watched: Vec<(Watching, Arc<Replay>)>,
    since: Instant,
}

impl Selected {
    /// How long it is before any changes.
    fn length_ms(&self) -> u32 {
        let song_ms = self.song.as_ref().map_or(0.0, Song::duration_ms) as u32;
        song_ms.max(self.map.notes.last().map_or(0, |note| note.time_ms))
    }

    /// Returns the song as it will be played, or starts making it if it isn't
    /// ready yet.
    fn mix_song(&mut self, mix: &Mix, proxy: &EventLoopProxy<Message>) -> Option<&Song> {
        let song = self.song.as_ref()?;
        let is_ready = self.mixed.as_ref().is_some_and(|mixed| mixed.mix == *mix);
        let is_mixing = self.mixing.as_ref().is_some_and(|(other, _)| other == mix);
        if !is_ready && !is_mixing {
            let handle = Arc::new(());
            let wanted = Arc::downgrade(&handle);
            self.mixing = Some((mix.clone(), handle));
            let changed = self.mixed.as_ref();
            let changed = changed.filter(|mixed| mixed.mix.changes == mix.changes);
            let changed = changed.map(|mixed| mixed.changed.clone());
            let (song, path, proxy) = (song.clone(), self.entry.path.clone(), proxy.clone());
            let mix = mix.clone();
            std::thread::spawn(move || {
                let wanted = || wanted.strong_count() > 0;
                let changed = changed.or_else(|| song.changed_while(&mix.changes, wanted));
                if let Some(changed) = changed {
                    let song = changed.with_hits(&mix.cues, &mix.sounds, mix.hit_volume);
                    let mixed = Box::new(Mixed { mix, changed, song });
                    // If this fails then the window is closed.
                    let _ = proxy.send_event(Message::Mixed(path, mixed));
                }
            });
        }
        let mixed = self.mixed.as_ref().filter(|_| is_ready);
        mixed.map(|mixed| &mixed.song)
    }

    /// Returns the song at the right speed and so on, if it has been made. The
    /// hits could still be from before something else changed.
    fn preview_song(&self, changes: Changes) -> Option<&Song> {
        let mixed = self.mixed.as_ref()?;
        (mixed.mix.changes == changes.of_song()).then_some(&mixed.song)
    }
}

/// What the launcher needs that takes a while to load, but doesn't need a window.
pub struct Preloaded {
    saved: Saved,
    library: Vec<Entry>,
    files: Result<GameFiles>,
}

impl Preloaded {
    pub fn load() -> Self {
        let saved = Saved::load();
        let (files, library) = std::thread::scope(|scope| {
            let files = scope.spawn(|| find_game(saved.game.as_deref()));
            let library = library::game_maps();
            let files = files.join();
            let files = files.unwrap_or_else(|panic| std::panic::resume_unwind(panic));
            (files, library)
        });
        Self {
            saved,
            library,
            files,
        }
    }
}

/// `executable` is where the user said it is, if they had to.
pub(crate) fn find_game(executable: Option<&Path>) -> Result<GameFiles> {
    match executable {
        Some(path) => GameFiles::open(path).or_else(|_| GameFiles::find()),
        None => GameFiles::find(),
    }
}

pub struct Launcher {
    saved: Saved,
    /// Maps in the game's library, and in the user's own folder of them.
    library: Vec<Entry>,
    /// How many maps there are in that folder, once they have been listed.
    folder_maps: Option<usize>,
    query: TextBox,
    /// The maps that match what is being searched for.
    found: Vec<Entry>,
    selected: Option<Selected>,
    /// `None` if the game couldn't be found.
    game: Option<Game>,
    /// What the chosen look has for hits and misses.
    sounds: Arc<Sounds>,
    renderer: Option<Renderer>,
    stage: Option<Stage>,
    preview: Option<wgpu::Texture>,
    sound: Preview,
    /// Whether anything has been chosen yet, as it would be a surprise if there
    /// was sound as soon as the window opens.
    has_chosen: bool,
    error: Option<String>,
    /// What to do once the song is ready.
    play_when_ready: Option<Mode>,
    /// Whether a file is being dragged over the window.
    pub dragging_file: bool,
    /// Those that were dropped since the last frame. They arrive one at a time,
    /// but should be opened together.
    dropped: Vec<PathBuf>,
    /// What is open, and the button that did so.
    menu: Option<(Menu, Rect)>,
    /// Explains what is under the mouse.
    tip: Option<Tip>,
    /// What is being dragged on the timeline.
    grab: Option<Grab>,
    /// Whether the options are for replays instead of a dance.
    shows_replays: bool,
    maps_scroll: Scroll,
    /// Whether the list should move to show the selected map.
    show_selected: bool,
    options_scroll: Scroll,
    replays_scroll: Scroll,
    settings_scroll: Scroll,
    /// The page of the settings that is open.
    tab: Option<Tab>,
    /// The kinds of anti-aliasing that can be used.
    sample_counts: Vec<u32>,
    /// Whether something changed that hasn't been saved, as it could still be
    /// being dragged.
    unsaved: bool,
    /// `None` if it couldn't be found.
    ffmpeg: Option<PathBuf>,
    /// Whether to say that it couldn't be, as it is needed.
    needs_ffmpeg: bool,
    recording: Option<Job>,
    /// The last video, until the user has seen that it is done.
    recorded: Option<PathBuf>,
    decoder: Sender<(PathBuf, Option<Vec<u8>>)>,
    proxy: EventLoopProxy<Message>,
}

impl Launcher {
    pub fn new(
        display: &Display,
        proxy: EventLoopProxy<Message>,
        preloaded: Preloaded,
        map: Option<PathBuf>,
    ) -> Self {
        let Preloaded {
            saved,
            library,
            files,
        } = preloaded;
        let mut launcher = Self {
            library,
            folder_maps: None,
            query: TextBox::new(),
            found: Vec::new(),
            selected: None,
            game: None,
            sounds: Arc::default(),
            renderer: None,
            stage: None,
            preview: None,
            sound: Preview::default(),
            has_chosen: false,
            error: None,
            play_when_ready: None,
            dragging_file: false,
            dropped: Vec::new(),
            menu: None,
            tip: None,
            grab: None,
            shows_replays: false,
            maps_scroll: Scroll::new("maps"),
            show_selected: false,
            options_scroll: Scroll::new("options"),
            replays_scroll: Scroll::new("replays"),
            settings_scroll: Scroll::new("settings"),
            tab: None,
            sample_counts: display.gpu.sample_counts.clone(),
            unsaved: false,
            ffmpeg: saved.ffmpeg(),
            needs_ffmpeg: false,
            recording: None,
            recorded: None,
            decoder: start_decoder(proxy.clone()),
            proxy,
            saved,
        };
        if let Err(error) = files.and_then(|files| launcher.load_game(files, display)) {
            launcher.show_error(&error);
        }
        let map = map.map(|path| std::path::absolute(&path).unwrap_or(path));
        let last = launcher
            .saved
            .selected
            .clone()
            .filter(|path| path.is_file());
        let first = launcher.entries().next().map(|entry| entry.path.clone());
        match (map, last.or(first)) {
            (Some(path), _) => launcher.open(&[path]),
            (None, Some(path)) => {
                launcher.try_select(&path);
                launcher.has_chosen = false;
            }
            (None, None) => {}
        }
        launcher.search();
        launcher.list_folder();
        launcher
    }

    pub fn settings(&self) -> Settings {
        self.saved.settings
    }

    /// Lists the maps in the user's folder on another thread, as there could be
    /// a lot to read.
    fn list_folder(&mut self) {
        self.folder_maps = None;
        if let Some(folder) = self.saved.maps_folder.clone() {
            let proxy = self.proxy.clone();
            std::thread::spawn(move || {
                let maps = library::maps_in(&folder);
                // If this fails then the window is closed.
                let _ = proxy.send_event(Message::Listed(folder, maps));
            });
        }
    }

    fn set_maps_folder(&mut self, folder: Option<PathBuf>) {
        self.saved.maps_folder = folder;
        self.saved.save();
        self.library = library::game_maps();
        self.search();
        self.list_folder();
    }

    /// Every map there is, with those that were opened from files first.
    fn entries(&self) -> impl Iterator<Item = &Entry> {
        self.saved.opened.iter().chain(&self.library)
    }

    /// Has to be called when the maps or what is being searched for changes.
    fn search(&mut self) {
        let query = self.query.text().to_lowercase();
        let words: Vec<_> = query.split_whitespace().collect();
        let found = self.entries().filter(|entry| entry.matches(&words));
        self.found = found.cloned().collect();
        self.show_selected = true;
    }

    fn show_error(&mut self, error: &anyhow::Error) {
        self.error = Some(format!("{error:#}"));
    }

    fn load_game(&mut self, files: GameFiles, display: &Display) -> Result<()> {
        let profile = self.saved.look.profile().unwrap_or_else(|error| {
            // A look that has gone missing shouldn't stop everything else.
            self.show_error(&error);
            self.saved.look = Look::Stock;
            Profile::default()
        });
        let game = Game { files, profile };
        self.renderer = Some(
            display
                .gpu
                .renderer(&game, self.saved.settings.graphics.samples)?,
        );
        self.sounds = Arc::new(game.sounds());
        self.game = Some(game);
        self.update_stage()
    }

    fn set_look(&mut self, look: Look, display: &Display) -> Result<()> {
        let profile = look.profile()?;
        let samples = self.saved.settings.graphics.samples;
        if let Some(game) = &mut self.game {
            let previous = std::mem::replace(&mut game.profile, profile);
            // The files it uses could be missing.
            let renderer = game
                .note_colours()
                .and_then(|_| display.gpu.renderer(game, samples));
            match renderer {
                Ok(renderer) => {
                    self.renderer = Some(renderer);
                    self.sounds = Arc::new(game.sounds());
                }
                Err(error) => {
                    game.profile = previous;
                    return Err(error);
                }
            }
        }
        self.saved.look = look;
        self.saved.save();
        self.update_stage()
    }

    fn set_settings(&mut self, settings: Settings, display: &Display) -> Result<()> {
        let previous = std::mem::replace(&mut self.saved.settings, settings);
        self.unsaved = true;
        let samples = settings.graphics.samples;
        if samples != previous.graphics.samples
            && let Some(game) = &self.game
        {
            self.renderer = Some(display.gpu.renderer(game, samples)?);
        }
        Ok(())
    }

    /// Has to be called when the map, look or song changes.
    fn update_stage(&mut self) -> Result<()> {
        self.stage = self.new_stage()?;
        Ok(())
    }

    fn new_stage(&self) -> Result<Option<Stage>> {
        Ok(match (&self.selected, &self.game) {
            (Some(selected), Some(game)) => {
                let map = &selected.map;
                let song_ms = selected.song.as_ref().map_or(0.0, Song::duration_ms);
                let mut stage = Stage::new(
                    &map.notes,
                    map.title.clone(),
                    map.star_rating,
                    song_ms,
                    game.profile.clone(),
                    game.note_colours()?,
                    Performance {
                        options: self.saved.dance,
                        changes: self.changes(),
                        replays: self.replays(),
                        rule: self.saved.rule,
                        ranking: self.saved.ranking,
                    },
                );
                stage.show_hud = self.saved.show_hud;
                Some(stage)
            }
            _ => None,
        })
    }

    fn replays(&self) -> Vec<Arc<Replay>> {
        let watched = self.selected.iter().flat_map(|selected| &selected.watched);
        watched.map(|(_, replay)| replay.clone()).collect()
    }

    fn is_replay(&self) -> bool {
        self.selected
            .as_ref()
            .is_some_and(|selected| !selected.watched.is_empty())
    }

    fn is_knockout(&self) -> bool {
        self.replays().len() > 1
    }

    /// How the selected map is played, which replays mostly decide themselves.
    fn changes(&self) -> Changes {
        Replay::shared_changes(&self.replays(), self.saved.changes)
    }

    fn load_replay(&self, watching: Watching) -> Result<(Watching, Arc<Replay>)> {
        let replay = match watching {
            Watching::Score(id) => Arc::new(Replay::load(id)?),
            Watching::Opened(i) => {
                let selected = self.selected.as_ref().context("no map is selected")?;
                let opened = selected.opened.get(i).cloned();
                opened.context("there is no replay to watch")?
            }
        };
        Ok((watching, replay))
    }

    fn toggle_replay(&mut self, watching: Watching) -> Result<()> {
        let selected = self.selected.as_ref().context("no map is selected")?;
        let mut watched = selected.watched.clone();
        match watched.iter().position(|(other, _)| *other == watching) {
            Some(i) => {
                watched.remove(i);
            }
            None => {
                ensure!(
                    watched.len() < MAX_PLAYERS,
                    "a knockout can have up to {MAX_PLAYERS} players"
                );
                watched.push(self.load_replay(watching)?);
            }
        }
        self.watch(watched)
    }

    fn watch(&mut self, replays: Vec<(Watching, Arc<Replay>)>) -> Result<()> {
        self.has_chosen = true;
        self.error = None;
        self.play_when_ready = None;
        self.shows_replays |= !replays.is_empty();
        if let Some(selected) = &mut self.selected {
            selected.watched = replays;
            selected.since = Instant::now();
        }
        self.update_stage()?;
        let mismatch = self.stage.as_ref().and_then(Stage::mismatch);
        self.error = mismatch.map(ToOwned::to_owned);
        Ok(())
    }

    fn dance(&mut self, style: Style) -> Result<()> {
        self.set_dance(Options {
            style,
            ..self.saved.dance
        });
        self.shows_replays = false;
        if self.is_replay() {
            if let Some(selected) = &mut self.selected {
                selected.last_watched = selected.watched.clone();
            }
            self.watch(Vec::new())?;
        }
        Ok(())
    }

    fn show_replays(&mut self) -> Result<()> {
        self.shows_replays = true;
        let Some(selected) = &mut self.selected else {
            return Ok(());
        };
        let mut replays = std::mem::take(&mut selected.last_watched);
        if replays.is_empty() {
            let opened = (!selected.opened.is_empty()).then_some(Watching::Opened(0));
            let newest = selected.scores.first();
            let newest = opened.or(newest.map(|score| Watching::Score(score.id)));
            let Some(newest) = newest else {
                return Ok(());
            };
            replays.push(self.load_replay(newest)?);
        }
        self.watch(replays)
    }

    /// Moves the preview to a time in the song.
    fn seek(&mut self, song_ms: f64) {
        let played_ms = self.changes().played_ms(song_ms);
        if let (Some(stage), Some(selected)) = (&self.stage, &mut self.selected) {
            let last_ms = stage.length_ms() - 1.0;
            selected.since = ago(played_ms.min(last_ms) - preview_start_ms(stage));
            self.has_chosen = true;
        }
    }

    fn set_dance(&mut self, options: Options) {
        self.saved.dance = options;
        self.unsaved = true;
        if let Some(stage) = &mut self.stage {
            stage.set_options(options);
        }
    }

    fn set_changes(&mut self, changes: Changes) -> Result<()> {
        let previous = self.changes();
        self.saved.changes = if self.is_replay() {
            Changes {
                start_ms: changes.start_ms,
                end_ms: changes.end_ms,
                ..self.saved.changes
            }
        } else {
            changes
        };
        self.unsaved = true;
        self.play_when_ready = None;
        let playing_ms = self.preview_ms();
        self.update_stage()?;
        let (Some(stage), Some(selected)) = (&self.stage, &mut self.selected) else {
            return Ok(());
        };
        // The preview goes to where it now starts, or else stays where it is.
        let is_cut = |changes: Changes| (changes.start_ms, changes.end_ms);
        let elapsed_ms = if is_cut(changes) != is_cut(previous) {
            0.0
        } else {
            changes.played_ms(previous.song_ms(playing_ms)) - preview_start_ms(stage)
        };
        selected.since = ago(elapsed_ms);
        Ok(())
    }

    /// What is being shown of the selected map, as a time while playing it.
    fn preview_ms(&self) -> f64 {
        let (Some(stage), Some(selected)) = (&self.stage, &self.selected) else {
            return 0.0;
        };
        let start_ms = preview_start_ms(stage);
        let elapsed_ms = selected.since.elapsed().as_secs_f64() * 1000.0;
        start_ms + elapsed_ms % (stage.length_ms() - start_ms).max(1.0)
    }

    /// Plays the song along with the picture, unless it isn't ready or the user
    /// is doing something else.
    fn play_preview(&mut self, has_focus: bool) {
        let (changes, picture_ms) = (self.changes(), self.preview_ms());
        let is_seeking = matches!(self.grab, Some((Handle::Now, _)));
        let (Some(stage), Some(selected)) = (&self.stage, &mut self.selected) else {
            return self.sound.stop();
        };
        match selected.preview_song(changes) {
            // It would only stutter while another part is being looked for.
            Some(song) if has_focus && self.has_chosen && !is_seeking => {
                let audio = self.saved.settings.audio;
                let time_ms = self.sound.follow(song, picture_ms, audio);
                selected.since = ago(time_ms - preview_start_ms(stage));
            }
            _ => self.sound.stop(),
        }
    }

    /// Stops the song until the next frame that has focus. There might not be
    /// any frames in the meantime, if the window is minimised.
    pub fn lost_focus(&mut self) {
        self.sound.stop();
    }

    /// The selected map's song, as it will be played.
    fn song(&mut self) -> Result<Song> {
        let stage = self.stage.as_ref().context("there is nothing to show")?;
        let mix = Mix {
            changes: self.changes().of_song(),
            cues: stage.cues().clone(),
            sounds: self.sounds.clone(),
            hit_volume: self.saved.settings.audio.hit_volume,
        };
        let selected = self.selected.as_mut().context("no map is selected")?;
        let song = selected.mix_song(&mix, &self.proxy);
        song.cloned().context("the song isn't ready")
    }

    /// Starts saving the selected map as a video, in the background.
    fn record(&mut self, display: &Display) -> Result<()> {
        self.play_when_ready = None;
        if self.recording.is_some() {
            return Ok(());
        }
        self.error = None;
        self.recorded = None;
        self.ffmpeg = self.saved.ffmpeg();
        self.needs_ffmpeg = self.ffmpeg.is_none();
        let Some(ffmpeg) = self.ffmpeg.clone() else {
            return Ok(());
        };
        let song = self.song()?;
        let selected = self.selected.as_ref().context("no map is selected")?;
        let title = selected.map.title.clone();
        let game = self.game.as_ref().context("there is nothing to show")?;
        let samples = self.saved.settings.graphics.samples;
        let scene = Scene {
            renderer: display.gpu.renderer(game, samples)?,
            stage: self.new_stage()?.context("there is nothing to show")?,
        };
        let recording = Recording {
            scene,
            song,
            video: self.saved.settings.video,
            ffmpeg,
            output: record::output_in(&self.saved.videos_folder(), &title),
        };
        self.recording = Some(Job::start(recording, title, display.gpu.clone()));
        Ok(())
    }

    /// Notices when a recording has ended.
    fn check_recording(&mut self) {
        if let Some(job) = &mut self.recording
            && let Some(result) = job.result()
        {
            match result {
                Ok(true) => self.recorded = Some(job.output.clone()),
                Ok(false) => {}
                Err(error) => self.error = Some(format!("{error:#}")),
            }
            self.recording = None;
        }
    }

    /// Selects a map that is in the list.
    fn select(&mut self, path: &Path) -> Result<()> {
        let mut map = Map::load(path)?;
        let listed = self.entries().find(|entry| entry.path == path);
        let entry = listed
            .cloned()
            .unwrap_or_else(|| Entry::from_map(path, &map));
        let audio = map.audio.take();
        // They are listed every time, as there could be a new one. Without the
        // game's data there just aren't any.
        let mut scores = replay::scores().unwrap_or_default();
        scores.retain(|score| score.is_for(path, &map.id));
        // It only stops when we do, so this can't fail.
        let _ = self.decoder.send((path.to_owned(), audio));
        self.selected = Some(Selected {
            entry,
            map,
            song: None,
            mixed: None,
            mixing: None,
            scores,
            opened: Vec::new(),
            watched: Vec::new(),
            last_watched: Vec::new(),
            since: Instant::now(),
        });
        // These were for the previous map.
        self.saved.changes.start_ms = 0;
        self.saved.changes.end_ms = None;
        self.grab = None;
        self.shows_replays = false;
        self.replays_scroll = Scroll::new("replays");
        self.play_when_ready = None;
        self.needs_ffmpeg = false;
        self.has_chosen = true;
        self.error = None;
        self.saved.selected = Some(path.to_owned());
        self.saved.save();
        self.update_stage()
    }

    fn try_select(&mut self, path: &Path) {
        if let Err(error) = self.select(path) {
            self.show_error(&error);
        }
    }

    /// Opens maps or replays from anywhere. If there are maps then only the last
    /// is shown, but replays are all shown together.
    fn open(&mut self, paths: &[PathBuf]) {
        let (replays, maps): (Vec<_>, Vec<_>) =
            paths.iter().partition(|path| replay::is_replay(path));
        let mut errors = Vec::new();
        for map in maps {
            errors.extend(self.open_map(map).err());
        }
        if !replays.is_empty() {
            errors.extend(self.open_replays(&replays).err());
        }
        if !errors.is_empty() {
            let errors: Vec<_> = errors.iter().map(|error| format!("{error:#}")).collect();
            self.error = Some(errors.join("\n"));
        }
    }

    fn open_map(&mut self, path: &Path) -> Result<()> {
        self.select(path)?;
        if let Some(selected) = &self.selected
            && !self.library.iter().any(|other| other.path == path)
        {
            self.saved.add_opened(selected.entry.clone());
            self.saved.save();
        }
        self.query.clear();
        self.search();
        Ok(())
    }

    /// Shows replays on their map, which has to be one that the player has. Any
    /// that can't be opened are left out, and the error says which.
    fn open_replays(&mut self, paths: &[&PathBuf]) -> Result<()> {
        let mut failed = Vec::new();
        let mut replays = Vec::new();
        for path in paths {
            match Replay::read(path) {
                Ok(replay) => replays.push((path, replay)),
                Err(error) => failed.push((file_name(path), error)),
            }
        }
        // The first with a map that can be shown decides which map it is.
        let mut replays = replays.into_iter();
        let first = loop {
            let Some((path, replay)) = replays.next() else {
                bail!(describe_failed(&failed));
            };
            match self.select_map_of(&replay) {
                Ok(()) => break replay,
                Err(error) => failed.push((file_name(path), error)),
            }
        };
        let rest = replays.map(|(_, replay)| replay);
        let (replays, others) = Replay::on_one_map(std::iter::once(first).chain(rest).collect());
        let selected = self.selected.as_mut().context("no map is selected")?;
        let opened = &mut selected.opened;
        let mut watched = Vec::new();
        for replay in replays {
            let place = opened.iter().position(|other| **other == replay);
            let place = place.unwrap_or_else(|| {
                opened.push(Arc::new(replay));
                opened.len() - 1
            });
            let watching = Watching::Opened(place);
            if !watched.iter().any(|(other, _)| *other == watching) {
                watched.push((watching, opened[place].clone()));
            }
        }
        let left_out = watched.len().saturating_sub(MAX_PLAYERS);
        watched.truncate(MAX_PLAYERS);
        self.watch(watched)?;
        // There could already be something to say about how they are shown.
        let mut notices: Vec<_> = self.error.take().into_iter().collect();
        if left_out > 0 {
            notices.push(format!(
                "a knockout can have up to {MAX_PLAYERS} players, so {left_out} were left out"
            ));
        }
        if others > 0 {
            notices.push(format!("left out replays on other maps ({others})"));
        }
        if !failed.is_empty() {
            notices.push(describe_failed(&failed));
        }
        ensure!(notices.is_empty(), notices.join("\n"));
        Ok(())
    }

    /// Selects the map that a replay is on, if it isn't already.
    fn select_map_of(&mut self, replay: &Replay) -> Result<()> {
        let selected = self.selected.as_ref();
        // It might only be selected, and not in the game's library.
        let is_selected = selected
            .is_some_and(|selected| !replay.map_id.is_empty() && selected.map.id == replay.map_id);
        match replay.map() {
            Ok(map) if selected.is_none_or(|selected| selected.entry.path != map) => {
                self.open_map(&map)
            }
            Err(error) if !is_selected => Err(error),
            _ => Ok(()),
        }
    }

    pub fn dropped(&mut self, path: PathBuf) {
        self.dragging_file = false;
        self.dropped.push(path);
    }

    fn open_dropped(&mut self, display: &Display) {
        let is_settings = |path: &PathBuf| {
            path.extension().is_some_and(|extension| {
                ["rhs", "json"]
                    .iter()
                    .any(|e| extension.eq_ignore_ascii_case(e))
            })
        };
        let dropped = std::mem::take(&mut self.dropped);
        let (settings, others): (Vec<_>, Vec<_>) = dropped.into_iter().partition(is_settings);
        for path in settings {
            self.message(Message::Picked(Pick::Settings, path), display);
        }
        if !others.is_empty() {
            self.open(&others);
        }
    }

    pub fn message(&mut self, message: Message, display: &Display) {
        let result = match message {
            Message::Decoded(path, song) => match (&mut self.selected, *song) {
                (Some(selected), Ok(song)) if selected.entry.path == path => {
                    selected.song = Some(song);
                    self.update_stage()
                }
                (Some(selected), Err(error)) if selected.entry.path == path => {
                    self.play_when_ready = None;
                    Err(error)
                }
                // Another map has been selected since.
                _ => Ok(()),
            },
            Message::Mixed(path, mixed) => {
                if let Some(selected) = &mut self.selected
                    && selected.entry.path == path
                    && selected
                        .mixing
                        .as_ref()
                        .is_some_and(|(mix, _)| *mix == mixed.mix)
                {
                    selected.mixing = None;
                    selected.mixed = Some(*mixed);
                }
                Ok(())
            }
            Message::Opened(paths) => {
                self.open(&paths);
                Ok(())
            }
            Message::Picked(Pick::Map, path) => {
                self.open(&[path]);
                Ok(())
            }
            Message::Picked(Pick::Settings, path) => {
                self.error = None;
                self.set_look(Look::File(path), display)
            }
            Message::Picked(Pick::Game, path) => {
                self.error = None;
                let previous = self.saved.game.replace(path);
                let files = find_game(self.saved.game.as_deref());
                let result = files.and_then(|files| self.load_game(files, display));
                if result.is_err() {
                    self.saved.game = previous;
                }
                self.saved.save();
                result
            }
            Message::Picked(Pick::MapsFolder, folder) => {
                self.set_maps_folder(Some(folder));
                Ok(())
            }
            Message::Picked(Pick::VideosFolder, folder) => {
                self.saved.videos_folder = Some(folder);
                self.saved.save();
                Ok(())
            }
            Message::Picked(Pick::Ffmpeg, path) => {
                self.saved.ffmpeg = Some(path);
                self.saved.save();
                self.ffmpeg = self.saved.ffmpeg();
                self.needs_ffmpeg = false;
                Ok(())
            }
            Message::Listed(folder, maps) => {
                // Another could have been chosen since.
                if self.saved.maps_folder.as_ref() == Some(&folder) {
                    self.folder_maps = Some(maps.len());
                    library::merge(&mut self.library, maps);
                    self.search();
                }
                Ok(())
            }
        };
        if let Err(error) = result {
            self.show_error(&error);
        }
    }

    pub fn key(&mut self, key: &Key, text: Option<&str>, modifiers: ModifiersState) {
        if self.tab.is_some() {
            if *key == Key::Named(NamedKey::Escape) {
                self.tab = None;
            }
            return;
        }
        // Together with Alt it is used to type some letters.
        let ctrl = modifiers.control_key() && !modifiers.alt_key();
        let movement = match key {
            Key::Named(NamedKey::ArrowLeft) if ctrl => Some(Move::WordLeft),
            Key::Named(NamedKey::ArrowLeft) => Some(Move::Left),
            Key::Named(NamedKey::ArrowRight) if ctrl => Some(Move::WordRight),
            Key::Named(NamedKey::ArrowRight) => Some(Move::Right),
            Key::Named(NamedKey::Home) => Some(Move::Start),
            Key::Named(NamedKey::End) => Some(Move::End),
            _ => None,
        };
        if let Some(to) = movement {
            return self.query.go(to, modifiers.shift_key());
        }
        match key {
            Key::Character(letter) if ctrl => {
                if letter.eq_ignore_ascii_case("a") {
                    self.query.select_all();
                }
            }
            Key::Named(NamedKey::ArrowDown) => self.select_nearby(1),
            Key::Named(NamedKey::ArrowUp) => self.select_nearby(-1),
            Key::Named(NamedKey::Enter) => self.play(Mode::Watch),
            Key::Named(NamedKey::Escape) if self.menu.is_some() => self.menu = None,
            Key::Named(NamedKey::Escape) => {
                self.query.clear();
                self.search();
            }
            Key::Named(NamedKey::Backspace) => {
                self.query
                    .delete(if ctrl { Move::WordLeft } else { Move::Left });
                self.search();
            }
            Key::Named(NamedKey::Delete) => {
                self.query
                    .delete(if ctrl { Move::WordRight } else { Move::Right });
                self.search();
            }
            _ => {
                self.query.add(text.unwrap_or_default());
                self.search();
            }
        }
    }

    fn select_nearby(&mut self, step: isize) {
        let found = &self.found;
        let current = self.selected.as_ref().and_then(|selected| {
            found
                .iter()
                .position(|entry| entry.path == selected.entry.path)
        });
        let next = match current {
            Some(i) => i.saturating_add_signed(step).min(found.len().max(1) - 1),
            None => 0,
        };
        if current != Some(next)
            && let Some(entry) = found.get(next)
        {
            let path = entry.path.clone();
            self.try_select(&path);
        }
        self.show_selected = true;
    }

    fn play(&mut self, mode: Mode) {
        self.play_when_ready = self.can_play().then_some(mode);
    }

    fn can_play(&self) -> bool {
        self.stage.is_some() && self.renderer.is_some()
    }

    /// What to show on Discord.
    pub fn status(&self) -> Status {
        let recording = self.recording.as_ref().filter(|job| !job.is_cancelled());
        match (recording, self.tab) {
            (Some(job), _) => job.status(),
            (None, Some(_)) => Status::ChangingSettings,
            (None, None) => Status::ChoosingMap,
        }
    }

    /// Draws a frame. Returns whether to start playing.
    pub fn frame(
        &mut self,
        ui: &mut Ui,
        display: &Display,
        target: &wgpu::Texture,
        size: Vec2,
    ) -> bool {
        self.check_recording();
        self.open_dropped(display);
        let (action, preview_size) = self.view(ui, size);
        let (device, queue) = (&display.gpu.device, &display.gpu.queue);
        let mut encoder = device.create_command_encoder(&Default::default());
        if let Some(size) = preview_size {
            self.draw_preview(display, &mut encoder, size);
        }
        let preview = self.stage.as_ref().and(self.preview.as_ref());
        ui.draw(
            device,
            queue,
            &mut encoder,
            target,
            preview,
            Some(BACKGROUND),
        );
        queue.submit([encoder.finish()]);

        let result = match action {
            Some(Action::Select(path)) => self.select(&path),
            Some(Action::Pick(pick)) => {
                pick_file(pick, &display.window, self.proxy.clone());
                Ok(())
            }
            Some(Action::SetLook(look)) => {
                self.error = None;
                self.set_look(look, display)
            }
            Some(Action::ToggleHud) => {
                self.saved.show_hud = !self.saved.show_hud;
                self.saved.save();
                self.update_stage()
            }
            Some(Action::SetDance(options)) => {
                self.set_dance(options);
                Ok(())
            }
            Some(Action::Dance(style)) => self.dance(style),
            Some(Action::ShowReplays) => self.show_replays(),
            Some(Action::Watch(watching)) => self
                .load_replay(watching)
                .and_then(|replay| self.watch(vec![replay])),
            Some(Action::ToggleReplay(watching)) => self.toggle_replay(watching),
            Some(Action::SetRule(rule)) => {
                self.saved.rule = rule;
                self.saved.save();
                self.update_stage()
            }
            Some(Action::SetRanking(ranking)) => {
                self.saved.ranking = ranking;
                self.saved.save();
                self.update_stage()
            }
            Some(Action::SetChanges(changes)) => self.set_changes(changes),
            Some(Action::SetSettings(settings)) => self.set_settings(settings, display),
            Some(Action::RemoveMapsFolder) => {
                self.set_maps_folder(None);
                Ok(())
            }
            Some(Action::ResetVideosFolder) => {
                self.saved.videos_folder = None;
                self.saved.save();
                Ok(())
            }
            Some(Action::Seek(song_ms)) => {
                self.seek(song_ms);
                Ok(())
            }
            Some(Action::CancelRecording) => {
                if let Some(job) = &self.recording {
                    job.cancel();
                }
                Ok(())
            }
            Some(Action::ShowRecorded) => {
                if let Some(path) = &self.recorded {
                    record::show_in_folder(path);
                }
                Ok(())
            }
            Some(Action::DismissRecorded) => {
                self.recorded = None;
                Ok(())
            }
            Some(Action::Play(mode)) => {
                self.play(mode);
                Ok(())
            }
            None => Ok(()),
        };
        if let Err(error) = result {
            self.show_error(&error);
        }
        if self.unsaved && ui.mouse.pressed_at.is_none() {
            self.unsaved = false;
            self.saved.save();
        }
        // This can take a while, so it starts before it is needed, but not while
        // something is still being dragged.
        let ready = ui.mouse.pressed_at.is_none() && self.song().is_ok();
        self.play_preview(display.window.has_focus());
        match self.play_when_ready.filter(|_| ready && self.can_play()) {
            Some(Mode::Watch) => true,
            Some(Mode::Record) => {
                if let Err(error) = self.record(display) {
                    self.show_error(&error);
                }
                false
            }
            None => false,
        }
    }

    fn draw_preview(
        &mut self,
        display: &Display,
        encoder: &mut wgpu::CommandEncoder,
        [width, height]: [u32; 2],
    ) {
        // It repeats, leaving out any silence at the start.
        let time_ms = self.preview_ms();
        let (Some(renderer), Some(stage)) = (&mut self.renderer, &mut self.stage) else {
            return;
        };
        stage.is_preview = true;
        let texture = match self.preview.take() {
            Some(texture) if (texture.width(), texture.height()) == (width, height) => texture,
            _ => display.gpu.picture(width, height),
        };
        let texture = self.preview.insert(texture);
        let (device, queue) = (&display.gpu.device, &display.gpu.queue);
        renderer.draw(device, queue, encoder, texture, stage, time_ms);
    }

    /// Hands over what is needed to play the selected map. It has to be given
    /// back with [`Self::finished`].
    pub fn start(&mut self) -> Result<(Scene, Song, String)> {
        self.play_when_ready = None;
        let song = self.song()?;
        let selected = self.selected.as_ref().context("no map is selected")?;
        let mut scene = Scene {
            stage: self.stage.take().context("there is nothing to show")?,
            renderer: self.renderer.take().context("there is nothing to show")?,
        };
        scene.stage.is_preview = false;
        self.sound.stop();
        self.has_chosen = true;
        Ok((scene, song, selected.map.title.clone()))
    }

    pub fn finished(&mut self, scene: Scene, result: Result<()>) {
        self.stage = Some(scene.stage);
        self.renderer = Some(scene.renderer);
        if let Some(selected) = &mut self.selected {
            selected.since = Instant::now();
        }
        if let Err(error) = result {
            self.show_error(&error);
        }
    }
}

fn file_name(path: &Path) -> String {
    let name = path.file_name().unwrap_or(path.as_os_str());
    name.to_string_lossy().into_owned()
}

/// Says which replays couldn't be opened and why, with a line for each. If there
/// are a lot then only some are named, as it is shown on top of the preview.
fn describe_failed(failed: &[(String, anyhow::Error)]) -> String {
    const MAX_NAMED: usize = 5;
    let reason =
        |(name, error): &(String, anyhow::Error)| format!("{name}: {}", error.root_cause());
    if let [only] = failed {
        return format!("could not open {}", reason(only));
    }
    let mut lines = vec![format!("could not open {} replays:", failed.len())];
    lines.extend(failed.iter().take(MAX_NAMED).map(reason));
    if failed.len() > MAX_NAMED {
        lines.push(format!("and {} more", failed.len() - MAX_NAMED));
    }
    lines.join("\n")
}

/// The time that was `ms` ago, or now if that is in the future.
fn ago(ms: f64) -> Instant {
    let now = Instant::now();
    let elapsed = Duration::from_secs_f64(ms.max(0.0) / 1000.0);
    now.checked_sub(elapsed).unwrap_or(now)
}

/// Where the preview starts from.
fn preview_start_ms(stage: &Stage) -> f64 {
    stage.first_note_ms() - 1000.0
}

/// Decodes songs on another thread, as it can take a while. Only the newest
/// one matters, so any others that are waiting are skipped.
fn start_decoder(proxy: EventLoopProxy<Message>) -> Sender<(PathBuf, Option<Vec<u8>>)> {
    let (sender, receiver) = channel();
    std::thread::spawn(move || {
        while let Ok(first) = receiver.recv() {
            let (path, audio) = receiver.try_iter().last().unwrap_or(first);
            let message = Message::Decoded(path, Box::new(Song::decode(audio)));
            if proxy.send_event(message).is_err() {
                break; // the window is closed
            }
        }
    });
    sender
}

/// Asks the user for a file. This is on another thread as the preview should
/// keep moving in the meantime.
fn pick_file(pick: Pick, window: &Window, proxy: EventLoopProxy<Message>) {
    let dialog = rfd::FileDialog::new().set_parent(window);
    let dialog = match pick {
        Pick::Map => dialog
            .set_title("Open a map or replays")
            .add_filter("Rhythia maps and replays", &["sspm", "rhc", "rhr"]),
        Pick::Settings => dialog
            .set_title("Open a Rhythia skin or settings")
            .add_filter("Rhythia skins and settings", &["rhs", "json"]),
        Pick::Game => dialog
            .set_title("Where is rhythia.exe?")
            .add_filter("Rhythia", &["exe"]),
        Pick::MapsFolder => dialog.set_title("Choose a folder with maps"),
        Pick::VideosFolder => dialog.set_title("Choose where to save videos"),
        Pick::Ffmpeg => dialog
            .set_title("Where is ffmpeg.exe?")
            .add_filter("ffmpeg", &["exe"]),
    };
    std::thread::spawn(move || {
        if pick == Pick::Map {
            if let Some(paths) = dialog.pick_files() {
                // If this fails then the window is closed.
                let _ = proxy.send_event(Message::Opened(paths));
            }
            return;
        }
        let path = match pick {
            Pick::MapsFolder | Pick::VideosFolder => dialog.pick_folder(),
            _ => dialog.pick_file(),
        };
        if let Some(path) = path {
            // If this fails then the window is closed.
            let _ = proxy.send_event(Message::Picked(pick, path));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replays_that_failed_are_named() {
        let failed = |count: usize| -> Vec<_> {
            let error = || anyhow::anyhow!("too old").context("could not read the replay");
            (1..=count).map(|i| (format!("{i}.rhr"), error())).collect()
        };
        assert_eq!(describe_failed(&failed(1)), "could not open 1.rhr: too old");
        assert_eq!(
            describe_failed(&failed(2)),
            "could not open 2 replays:\n1.rhr: too old\n2.rhr: too old"
        );
        let many = describe_failed(&failed(8));
        assert!(many.ends_with("5.rhr: too old\nand 3 more"), "{many}");
    }
}
