//! The window, which shows the launcher or a map being played.

use std::path::PathBuf;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, Result, bail};
use glam::{Vec2, Vec4};
use wgpu::CurrentSurfaceTexture;
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalSize};
use winit::event::{ElementState, KeyEvent, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::window::{CursorIcon, Fullscreen, Window, WindowId};

use crate::audio::{Playback, Song};
use crate::debug::{Debug, FrameTimes};
use crate::discord::{Discord, Status, Watching};
use crate::game::Game;
use crate::gpu::Gpu;
use crate::launcher::{Launcher, Message, Preloaded, saved_settings};
use crate::map::Map;
use crate::render::{Performance, Scene, Stage};
use crate::settings::{Graphics, Settings};
use crate::ui::{Align, Rect, Style, Ui, theme};

const TITLE: &str = "rhycochet";

/// Opens the launcher, optionally with a map already selected.
pub fn launch(map: Option<PathBuf>) -> Result<()> {
    // This can be done while the window opens.
    let preloaded = std::thread::spawn(Preloaded::load);
    run(Start::Launcher(map, preloaded))
}

/// Plays the map in a window until it ends or the window is closed. Graphics
/// and audio settings are those chosen in the launcher.
pub fn play(map: Map, performance: Performance, game: Game, show_hud: bool) -> Result<()> {
    let changes = performance.changes;
    let song = Song::decode(map.audio)?;
    let mut stage = Stage::new(
        &map.notes,
        map.title.clone(),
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
    stage.show_hud = show_hud;
    let settings = saved_settings();
    let song = song.changed(&changes);
    let song = song.with_hits(stage.cues(), &game.sounds(), settings.audio.hit_volume);
    run(Start::Play(Box::new(PlayOnly {
        title: map.title,
        song,
        stage,
        game,
        settings,
    })))
}

fn run(start: Start) -> Result<()> {
    let event_loop = EventLoop::with_user_event().build()?;
    let mut app = App {
        proxy: event_loop.create_proxy(),
        start: Some(start),
        running: None,
        result: Ok(()),
    };
    event_loop.run_app(&mut app)?;
    app.result
}

/// What to do once the window is open.
enum Start {
    Launcher(Option<PathBuf>, JoinHandle<Preloaded>),
    Play(Box<PlayOnly>),
}

struct PlayOnly {
    title: String,
    song: Song,
    stage: Stage,
    game: Game,
    settings: Settings,
}

struct App {
    proxy: EventLoopProxy<Message>,
    /// Taken when the window opens.
    start: Option<Start>,
    /// Set once the window is open, before which there is nothing to do.
    running: Option<Running>,
    /// How it ended, as event handlers can't return errors.
    result: Result<()>,
}

struct Running {
    display: Display,
    /// `None` when only playing one map.
    launcher: Option<Launcher>,
    ui: Ui,
    playing: Option<Playing>,
    /// Whether to show the debug view while playing.
    debug: bool,
    /// What vertical sync has to be changed to, which can't be done while there
    /// is a frame being drawn. The launcher always has it, as there is no use
    /// in drawing more often.
    changed_vsync: Option<bool>,
    /// Which of Ctrl, Alt and so on are held.
    modifiers: ModifiersState,
    /// `None` if it is turned off.
    discord: Option<Discord>,
}

/// A map being played.
struct Playing {
    title: String,
    scene: Scene,
    playback: Playback,
    graphics: Graphics,
    limiter: Limiter,
    counter: Counter,
    /// What to draw to if that isn't the window itself.
    picture: Option<wgpu::Texture>,
}

impl Playing {
    fn new(title: String, scene: Scene, playback: Playback, graphics: Graphics) -> Self {
        Self {
            title,
            scene,
            playback,
            limiter: Limiter::new(graphics.fps_limit),
            counter: Counter::new(),
            graphics,
            picture: None,
        }
    }

    fn status(&mut self) -> Status {
        let stage = &self.scene.stage;
        let performance = stage.performance();
        let what = match &performance.replays[..] {
            [] => Watching::Dance(performance.options.style),
            [replay] => Watching::Replay(replay.player.clone()),
            replays => Watching::Knockout(replays.len()),
        };
        let left_ms = (stage.length_ms() - self.playback.time_ms()).max(0.0);
        Status::Watching {
            title: self.title.clone(),
            what,
            ends: SystemTime::now() + Duration::from_secs_f64(left_ms / 1000.0),
        }
    }

    fn draw(
        &mut self,
        ui: &mut Ui,
        display: &Display,
        target: &wgpu::Texture,
        time_ms: f64,
        debug: bool,
    ) {
        let start = Instant::now();
        self.draw_frame(ui, display, target, time_ms, debug);
        self.counter.count(start.elapsed());
    }

    fn draw_frame(
        &mut self,
        ui: &mut Ui,
        display: &Display,
        target: &wgpu::Texture,
        time_ms: f64,
        debug: bool,
    ) {
        let window = [target.width(), target.height()];
        let resolution = self.graphics.resolution.filter(|&size| size != window);
        let picture = resolution.map(|[width, height]| {
            &*self
                .picture
                .get_or_insert_with(|| display.gpu.picture(width, height))
        });
        let (device, queue) = (&display.gpu.device, &display.gpu.queue);
        // Everything is submitted at once, as doing so takes a while.
        let mut encoder = device.create_command_encoder(&Default::default());
        let Scene { renderer, stage } = &mut self.scene;
        let map_target = picture.unwrap_or(target);
        renderer.draw(device, queue, &mut encoder, map_target, stage, time_ms);

        if picture.is_none() && !self.graphics.show_fps && !debug {
            queue.submit([encoder.finish()]);
            return;
        }
        let scale = display.window.scale_factor() as f32;
        let window_pixels = window;
        let window = Vec2::from(window.map(|side| side as f32)) / scale;
        ui.begin(scale);
        if let Some(picture) = picture {
            let size = Vec2::new(picture.width() as f32, picture.height() as f32);
            ui.picture(fit(size, window));
        }
        if debug {
            Debug {
                title: &self.title,
                stage,
                time_ms,
                graphics: &self.graphics,
                gpu: &display.gpu,
                resolution: [map_target.width(), map_target.height()],
                window: window_pixels,
                drawn: renderer.drawn(),
                samples: renderer.samples(),
                draw: &self.counter.draw,
                work: &self.counter.work,
                times: &self.counter.times,
            }
            .draw(ui);
        } else if self.graphics.show_fps {
            const LINE_HEIGHT: f32 = 18.0;
            const VALUES_LEFT: f32 = 40.0;
            let label = Style::new(12.0, theme::MUTED);
            let value = Style::new(12.0, theme::TEXT);
            let lines = [("Draw", &self.counter.draw), ("Work", &self.counter.work)];
            let widths = lines.map(|(_, text)| ui.width(text, value));
            let width = VALUES_LEFT + widths[0].max(widths[1]);
            let size = Vec2::new(width + 20.0, 2.0 * LINE_HEIGHT + 10.0);
            let corner = window - size - 12.0;
            let back = Rect::new(corner.x, corner.y, size.x, size.y);
            ui.fill(back, 6.0, theme::PANEL.with_w(0.75));
            for (i, (name, text)) in lines.into_iter().enumerate() {
                let x = corner.x + 10.0;
                let y = corner.y + 5.0 + (i as f32 + 0.5) * LINE_HEIGHT;
                ui.text(name, x, y, Align::Left, VALUES_LEFT, label);
                ui.text(text, x + VALUES_LEFT, y, Align::Left, width, value);
            }
        }
        let background = picture.map(|_| Vec4::W);
        ui.draw(device, queue, &mut encoder, target, picture, background);
        queue.submit([encoder.finish()]);
    }
}

/// The largest area of a window with the same shape as `size`, in its middle.
fn fit(size: Vec2, window: Vec2) -> Rect {
    let size = size * (window / size).min_element();
    let corner = (window - size) / 2.0;
    Rect::new(corner.x, corner.y, size.x, size.y)
}

/// Keeps frames from being drawn more often than they should be.
struct Limiter {
    interval: Option<Duration>,
    next: Instant,
}

impl Limiter {
    fn new(fps: Option<u32>) -> Self {
        Self {
            interval: fps.map(|fps| Duration::from_secs(1) / fps),
            next: Instant::now(),
        }
    }

    fn wait(&mut self) {
        /// Sleeping can take a little longer than it was asked to.
        const SLEEP_ERROR: Duration = Duration::from_millis(1);
        let Some(interval) = self.interval else {
            return;
        };
        let left = self.next.saturating_duration_since(Instant::now());
        if left > SLEEP_ERROR {
            std::thread::sleep(left - SLEEP_ERROR);
        }
        while Instant::now() < self.next {
            std::hint::spin_loop();
        }
        // After a frame that is late, the next can be early to make up for it.
        self.next = (self.next + interval).max(Instant::now());
    }
}

/// Measures how often there are frames, and how long they take.
struct Counter {
    since: Instant,
    frames: u32,
    worked: Duration,
    /// The time from one frame to the next.
    draw: String,
    /// How much of that was spent preparing the frame, rather than waiting for
    /// the screen or the limit.
    work: String,
    times: FrameTimes,
}

impl Counter {
    fn new() -> Self {
        Self {
            since: Instant::now(),
            frames: 0,
            worked: Duration::ZERO,
            draw: "–".to_owned(),
            work: "–".to_owned(),
            times: FrameTimes::new(),
        }
    }

    fn count(&mut self, worked: Duration) {
        /// How long to measure for, as it would be hard to read if it changed
        /// every frame.
        const PERIOD: Duration = Duration::from_millis(500);
        self.times.count();
        self.frames += 1;
        self.worked += worked;
        let elapsed = self.since.elapsed();
        if elapsed >= PERIOD {
            [self.draw, self.work] = describe_frames(self.frames, elapsed, self.worked);
            self.frames = 0;
            self.worked = Duration::ZERO;
            self.since = Instant::now();
        }
    }
}

fn describe_frames(frames: u32, elapsed: Duration, worked: Duration) -> [String; 2] {
    let ms = |total: Duration| total.as_secs_f64() * 1000.0 / f64::from(frames);
    let interval = ms(elapsed);
    [
        format!("{:.0} FPS ({interval:.2} ms)", 1000.0 / interval),
        format!("{:.2} ms", ms(worked)),
    ]
}

impl App {
    fn open(&mut self, event_loop: &ActiveEventLoop) -> Result<()> {
        let Some(start) = self.start.take() else {
            return Ok(()); // already open
        };
        let (title, size) = match &start {
            Start::Launcher(..) => (TITLE, LogicalSize::new(1280.0, 760.0)),
            Start::Play(play) => (&*play.title, LogicalSize::new(1280.0, 720.0)),
        };
        let size = fit_screen(event_loop, size);
        let mut attributes = Window::default_attributes()
            .with_title(title)
            .with_inner_size(size);
        #[cfg(windows)]
        {
            // It is shown once there is something in it.
            attributes = with_icon(attributes, event_loop).with_visible(false);
        }
        if matches!(start, Start::Launcher(..)) {
            attributes = attributes.with_min_inner_size(LogicalSize::new(900, 480));
        }
        if let Start::Play(play) = &start
            && play.settings.graphics.fullscreen
        {
            attributes = attributes.with_fullscreen(Some(Fullscreen::Borderless(None)));
        }
        let window = event_loop
            .create_window(attributes)
            .context("could not open a window")?;
        #[cfg(windows)]
        crate::splash::show(&window);
        let mut display = pollster::block_on(Display::new(event_loop, window))?;
        let ui = Ui::new(&display.gpu.device, display.gpu.format)?;
        let running = match start {
            Start::Launcher(map, preloaded) => {
                let preloaded = preloaded.join();
                let preloaded = preloaded.unwrap_or_else(|panic| std::panic::resume_unwind(panic));
                let launcher = Launcher::new(&display, self.proxy.clone(), preloaded, map);
                let discord = launcher.settings().discord;
                Running {
                    discord: discord.then(|| Discord::new(launcher.status())),
                    display,
                    launcher: Some(launcher),
                    ui,
                    playing: None,
                    debug: false,
                    changed_vsync: None,
                    modifiers: ModifiersState::default(),
                }
            }
            Start::Play(play) => {
                let Settings {
                    graphics,
                    audio,
                    discord,
                    ..
                } = play.settings;
                display.set_vsync(graphics.vsync);
                let scene = Scene {
                    renderer: display.gpu.renderer(&play.game, graphics.samples)?,
                    stage: play.stage,
                };
                // The renderer takes a moment to set up, so the song must come
                // second.
                let playback = play.song.play(audio)?;
                let mut playing = Playing::new(play.title, scene, playback, graphics);
                Running {
                    discord: discord.then(|| Discord::new(playing.status())),
                    display,
                    launcher: None,
                    ui,
                    playing: Some(playing),
                    debug: false,
                    changed_vsync: None,
                    modifiers: ModifiersState::default(),
                }
            }
        };
        running.show_mouse();
        running.display.window.request_redraw();
        self.running = Some(running);
        Ok(())
    }

    /// Runs something that can fail, which ends the program if it does.
    fn attempt(
        &mut self,
        event_loop: &ActiveEventLoop,
        action: impl FnOnce(&mut Self) -> Result<()>,
    ) {
        if let Err(error) = action(self) {
            self.result = Err(error);
            event_loop.exit();
        }
    }
}

impl Running {
    fn redraw(&mut self, event_loop: &ActiveEventLoop) -> Result<()> {
        if let Some(playing) = &mut self.playing {
            playing.limiter.wait();
        }
        let Some(frame) = self.display.next_frame()? else {
            // Drawing is what normally limits how often we get here.
            std::thread::sleep(Duration::from_millis(10));
            self.display.window.request_redraw();
            return Ok(());
        };
        // Getting a frame can wait for the screen, so check the time after.
        let ui = &mut self.ui;
        if let Some(playing) = &mut self.playing {
            let time_ms = playing.playback.time_ms();
            if time_ms >= playing.scene.stage.length_ms() {
                self.stop(event_loop);
            } else {
                playing.draw(ui, &self.display, &frame.texture, time_ms, self.debug);
            }
        } else if let Some(launcher) = &mut self.launcher {
            let scale = self.display.window.scale_factor() as f32;
            let size = Vec2::new(frame.texture.width() as f32, frame.texture.height() as f32);
            ui.begin(scale);
            let play = launcher.frame(ui, &self.display, &frame.texture, size / scale);
            // These only last for a frame.
            ui.mouse.click = None;
            ui.mouse.scroll = 0.0;
            self.display.window.set_cursor(if ui.over_button {
                CursorIcon::Pointer
            } else {
                CursorIcon::Default
            });
            let status = launcher.status();
            match &mut self.discord {
                // It could have just been turned on or off.
                _ if !launcher.settings().discord => self.discord = None,
                None => self.discord = Some(Discord::new(status)),
                Some(discord) => discord.show(status),
            }
            if play {
                self.play()?;
            }
        }
        self.display.window.pre_present_notify();
        self.display.gpu.queue.present(frame);
        if let Some(vsync) = self.changed_vsync.take() {
            self.display.set_vsync(vsync);
        }
        if !self.draws_directly() {
            self.display.window.request_redraw();
        }
        Ok(())
    }

    /// Whether to draw without asking Windows to be told to, which takes longer.
    /// A window needs that to not freeze while it is being moved.
    fn draws_directly(&self) -> bool {
        self.playing.is_some() && self.display.window.fullscreen().is_some()
    }

    /// Plays what is selected in the launcher.
    fn play(&mut self) -> Result<()> {
        if let Some(launcher) = &mut self.launcher {
            let Settings {
                graphics, audio, ..
            } = launcher.settings();
            let (scene, song, title) = launcher.start()?;
            match song.play(audio) {
                Ok(playback) => {
                    let window = &self.display.window;
                    window.set_title(&title);
                    if graphics.fullscreen {
                        window.set_fullscreen(Some(Fullscreen::Borderless(None)));
                    }
                    self.changed_vsync = Some(graphics.vsync);
                    let mut playing = Playing::new(title, scene, playback, graphics);
                    if let Some(discord) = &mut self.discord {
                        discord.show(playing.status());
                    }
                    self.playing = Some(playing);
                }
                Err(error) => launcher.finished(scene, Err(error)),
            }
        }
        self.show_mouse();
        Ok(())
    }

    /// Goes back to the launcher, or closes if there isn't one.
    fn stop(&mut self, event_loop: &ActiveEventLoop) {
        match (self.playing.take(), &mut self.launcher) {
            (Some(playing), Some(launcher)) => {
                launcher.finished(playing.scene, Ok(()));
                self.changed_vsync = Some(true);
                self.display.window.set_title(TITLE);
                self.display.window.set_fullscreen(None);
                self.show_mouse();
            }
            _ => event_loop.exit(),
        }
    }

    /// The mouse would only be in the way of a map being played.
    fn show_mouse(&self) {
        let window = &self.display.window;
        window.set_cursor_visible(self.playing.is_none());
    }

    fn toggle_fullscreen(&self) {
        let window = &self.display.window;
        let fullscreen = window.fullscreen().is_none();
        window.set_fullscreen(fullscreen.then_some(Fullscreen::Borderless(None)));
    }

    fn key(&mut self, event_loop: &ActiveEventLoop, event: &KeyEvent) {
        if event.state != ElementState::Pressed {
            return;
        }
        let key = &event.logical_key;
        match (&mut self.launcher, key) {
            (_, Key::Named(NamedKey::F11)) if !event.repeat => self.toggle_fullscreen(),
            (_, Key::Named(NamedKey::F3)) if self.playing.is_some() => {
                self.debug ^= !event.repeat;
            }
            (_, Key::Named(NamedKey::Escape)) if self.playing.is_some() => self.stop(event_loop),
            (Some(launcher), _) if self.playing.is_none() => {
                let ctrl = self.modifiers.control_key() && !self.modifiers.alt_key();
                launcher.key(key, event.text.as_deref(), ctrl);
            }
            _ => {}
        }
    }

    /// Handles what only matters to the launcher.
    fn launcher_event(&mut self, event: WindowEvent) {
        let scale = self.display.window.scale_factor();
        let Some(launcher) = &mut self.launcher else {
            return;
        };
        let mouse = &mut self.ui.mouse;
        match event {
            WindowEvent::CursorMoved { position, .. } => {
                let position = position.to_logical::<f32>(scale);
                mouse.position = Some(Vec2::new(position.x, position.y));
            }
            WindowEvent::CursorLeft { .. } => mouse.position = None,
            _ if self.playing.is_some() => {}
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => match state {
                ElementState::Pressed => mouse.pressed_at = mouse.position,
                ElementState::Released => {
                    let ends = mouse.pressed_at.take().zip(mouse.position);
                    mouse.click = ends.map(Into::into);
                }
            },
            WindowEvent::MouseWheel { delta, .. } => {
                mouse.scroll -= match delta {
                    MouseScrollDelta::LineDelta(_, lines) => lines * 80.0,
                    MouseScrollDelta::PixelDelta(position) => position.to_logical::<f32>(scale).y,
                };
            }
            WindowEvent::Focused(false) => launcher.lost_focus(),
            WindowEvent::HoveredFile(_) => launcher.dragging_file = true,
            WindowEvent::HoveredFileCancelled => launcher.dragging_file = false,
            WindowEvent::DroppedFile(path) => launcher.dropped(path),
            _ => {}
        }
    }
}

impl ApplicationHandler<Message> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        self.attempt(event_loop, |app| app.open(event_loop));
    }

    fn user_event(&mut self, _: &ActiveEventLoop, message: Message) {
        if let Some(running) = &mut self.running
            && let Some(launcher) = &mut running.launcher
        {
            launcher.message(message, &running.display);
        }
    }

    /// Each frame asks for the next one, but Windows can lose that while a file
    /// is being dropped, so this makes sure that there is always another.
    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        const CHECK: Duration = Duration::from_millis(10);
        let Some(running) = &mut self.running else {
            return;
        };
        if running.draws_directly() {
            event_loop.set_control_flow(ControlFlow::Poll);
            let result = running.redraw(event_loop);
            self.attempt(event_loop, |_| result);
        } else {
            running.display.window.request_redraw();
            event_loop.set_control_flow(ControlFlow::wait_duration(CHECK));
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let Some(running) = &mut self.running else {
            return;
        };
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => running.display.resize(size),
            WindowEvent::KeyboardInput { event, .. } => running.key(event_loop, &event),
            WindowEvent::ModifiersChanged(modifiers) => running.modifiers = modifiers.state(),
            WindowEvent::RedrawRequested => {
                let result = running.redraw(event_loop);
                self.attempt(event_loop, |_| result);
            }
            event => running.launcher_event(event),
        }
    }
}

/// Uses the program's own icon, which `build.rs` gives it.
/// Makes a window smaller if there wouldn't be room for it on the screen.
fn fit_screen(event_loop: &ActiveEventLoop, size: LogicalSize<f64>) -> LogicalSize<f64> {
    let Some(screen) = event_loop.primary_monitor() else {
        return size;
    };
    let room = screen.size().to_logical::<f64>(screen.scale_factor());
    // Leaves some space for the taskbar and title bar.
    LogicalSize::new(
        size.width.min(room.width * 0.95),
        size.height.min(room.height * 0.86),
    )
}

#[cfg(windows)]
fn with_icon(
    attributes: winit::window::WindowAttributes,
    event_loop: &ActiveEventLoop,
) -> winit::window::WindowAttributes {
    use winit::platform::windows::{IconExtWindows, WindowAttributesExtWindows};
    let monitor = event_loop.primary_monitor();
    let scale = monitor.map_or(1.0, |monitor| monitor.scale_factor());
    // If there isn't one then Windows has its own.
    let icon = |size: u32| {
        winit::window::Icon::from_resource(1, Some(LogicalSize::new(size, size).to_physical(scale)))
            .ok()
    };
    attributes
        .with_window_icon(icon(16))
        .with_taskbar_icon(icon(32))
}

/// How many frames can be queued up. Each is one that the picture is behind by,
/// which matters when they wait for the screen. Without vertical sync they are
/// so short that it is better for the GPU to always have something to do.
fn frame_latency(vsync: bool) -> u32 {
    if vsync { 1 } else { 2 }
}

async fn find_gpu(
    event_loop: &ActiveEventLoop,
    window: &Arc<Window>,
    backends: wgpu::Backends,
) -> Result<(wgpu::Surface<'static>, wgpu::Adapter)> {
    let display = Box::new(event_loop.owned_display_handle());
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends,
        ..wgpu::InstanceDescriptor::new_with_display_handle(display)
    });
    let surface = instance.create_surface(window.clone())?;
    let adapter = instance
        .request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: Some(&surface),
            ..Default::default()
        })
        .await
        .context("could not find a usable GPU")?;
    Ok((surface, adapter))
}

/// A window and what is needed to draw to it.
pub struct Display {
    pub window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    pub gpu: Gpu,
}

impl Display {
    async fn new(event_loop: &ActiveEventLoop, window: Window) -> Result<Self> {
        let window = Arc::new(window);
        let (surface, adapter) = match find_gpu(event_loop, &window, wgpu::Backends::VULKAN).await {
            Ok((surface, adapter)) if adapter.get_info().device_type != wgpu::DeviceType::Cpu => {
                (surface, adapter)
            }
            // Looking for every kind takes much longer, and is rarely needed.
            _ => find_gpu(event_loop, &window, wgpu::Backends::all()).await?,
        };
        let size = window.inner_size();
        let mut config = surface
            .get_default_config(&adapter, size.width.max(1), size.height.max(1))
            .context("the GPU can't draw to this window")?;
        let formats = surface.get_capabilities(&adapter).formats;
        let format = config.format.remove_srgb_suffix();
        if formats.contains(&format) {
            config.format = format;
        }
        config.present_mode = wgpu::PresentMode::AutoVsync;
        config.desired_maximum_frame_latency = frame_latency(true);
        let gpu = Gpu::new(&adapter, config.format).await?;
        surface.configure(&gpu.device, &config);

        Ok(Self {
            window,
            surface,
            config,
            gpu,
        })
    }

    fn resize(&mut self, size: PhysicalSize<u32>) {
        // Minimising a window can resize it to nothing, which isn't allowed.
        if size.width > 0 && size.height > 0 {
            self.config.width = size.width;
            self.config.height = size.height;
            self.surface.configure(&self.gpu.device, &self.config);
        }
    }

    fn set_vsync(&mut self, on: bool) {
        let mode = if on {
            wgpu::PresentMode::AutoVsync
        } else {
            wgpu::PresentMode::AutoNoVsync
        };
        if self.config.present_mode != mode {
            self.config.present_mode = mode;
            self.config.desired_maximum_frame_latency = frame_latency(on);
            self.surface.configure(&self.gpu.device, &self.config);
        }
    }

    /// Returns `None` if this frame should be skipped, such as when the window
    /// is minimised.
    fn next_frame(&self) -> Result<Option<wgpu::SurfaceTexture>> {
        match self.surface.get_current_texture() {
            CurrentSurfaceTexture::Success(frame) | CurrentSurfaceTexture::Suboptimal(frame) => {
                Ok(Some(frame))
            }
            CurrentSurfaceTexture::Timeout | CurrentSurfaceTexture::Occluded => Ok(None),
            CurrentSurfaceTexture::Outdated => {
                self.surface.configure(&self.gpu.device, &self.config);
                Ok(None)
            }
            CurrentSurfaceTexture::Lost | CurrentSurfaceTexture::Validation => {
                bail!("lost the connection to the window or GPU")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_fit_in_the_middle() {
        let size = Vec2::new(1920.0, 1080.0);
        let area = fit(size, Vec2::new(960.0, 740.0));
        assert_eq!(area, Rect::new(0.0, 100.0, 960.0, 540.0));
        let area = fit(size, Vec2::new(2020.0, 1080.0));
        assert_eq!(area, Rect::new(50.0, 0.0, 1920.0, 1080.0));
    }

    #[test]
    fn frames_are_described() {
        let ms = Duration::from_millis;
        let text = describe_frames(100, ms(500), ms(90));
        assert_eq!(text, ["200 FPS (5.00 ms)", "0.90 ms"]);
    }

    #[test]
    fn frames_are_limited() {
        let mut limiter = Limiter::new(Some(200));
        let start = Instant::now();
        for frame in 0..=40 {
            limiter.wait();
            if frame == 10 {
                std::thread::sleep(Duration::from_millis(7));
            }
        }
        let ms = start.elapsed().as_secs_f64() * 1000.0;
        // It can take longer if the computer is busy.
        assert!((199.0..390.0).contains(&ms), "took {ms} ms");
    }
}
