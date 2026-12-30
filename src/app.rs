//! The window, which shows the launcher or a map being played.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use glam::{Vec2, Vec4};
use wgpu::CurrentSurfaceTexture;
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalSize};
use winit::event::{ElementState, KeyEvent, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy};
use winit::keyboard::{Key, NamedKey};
use winit::window::{CursorIcon, Fullscreen, Window, WindowId};

use crate::audio::{Playback, Song};
use crate::dance::Options;
use crate::game::Game;
use crate::launcher::{Launcher, Message, saved_settings};
use crate::map::Map;
use crate::render::{Renderer, Stage};
use crate::settings::{Graphics, Settings};
use crate::ui::{Align, Rect, Style, Ui, Weight, theme};

const TITLE: &str = "rhycochet";

/// Opens the launcher, optionally with a map already selected.
pub fn launch(map: Option<PathBuf>) -> Result<()> {
    run(Start::Launcher(map))
}

/// Plays the map in a window until it ends or the window is closed. Graphics
/// and audio settings are those chosen in the launcher.
pub fn play(map: Map, options: Options, game: Game, show_hud: bool) -> Result<()> {
    let song = Song::decode(map.audio)?;
    let mut stage = Stage::new(
        map.notes,
        map.title.clone(),
        song.duration_ms(),
        game.profile.clone(),
        game.note_colours()?,
        options,
    );
    stage.show_hud = show_hud;
    run(Start::Play(Box::new(PlayOnly {
        title: map.title,
        song,
        stage,
        game,
        settings: saved_settings(),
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
    Launcher(Option<PathBuf>),
    Play(Box<PlayOnly>),
}

struct PlayOnly {
    title: String,
    song: Song,
    stage: Stage,
    game: Game,
    settings: Settings,
}

/// Everything needed to draw a map being played.
pub struct Scene {
    pub renderer: Renderer,
    pub stage: Stage,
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
    /// What vertical sync has to be changed to, which can't be done while there
    /// is a frame being drawn. The launcher always has it, as there is no use
    /// in drawing more often.
    changed_vsync: Option<bool>,
}

/// A map being played.
struct Playing {
    scene: Scene,
    playback: Playback,
    graphics: Graphics,
    limiter: Limiter,
    counter: Counter,
    /// What to draw to if that isn't the window itself.
    picture: Option<wgpu::Texture>,
}

impl Playing {
    fn new(scene: Scene, playback: Playback, graphics: Graphics) -> Self {
        Self {
            scene,
            playback,
            limiter: Limiter::new(graphics.fps_limit),
            counter: Counter::new(),
            graphics,
            picture: None,
        }
    }

    fn draw(&mut self, ui: &mut Ui, display: &Display, target: &wgpu::Texture, time_ms: f64) {
        let window = [target.width(), target.height()];
        let resolution = self.graphics.resolution.filter(|&size| size != window);
        let picture = resolution.map(|[width, height]| {
            &*self
                .picture
                .get_or_insert_with(|| display.picture(width, height))
        });
        let (device, queue) = (&display.device, &display.queue);
        let Scene { renderer, stage } = &mut self.scene;
        renderer.draw(device, queue, picture.unwrap_or(target), stage, time_ms);

        self.counter.count();
        if picture.is_none() && !self.graphics.show_fps {
            return;
        }
        let scale = display.window.scale_factor() as f32;
        let window = Vec2::from(window.map(|side| side as f32)) / scale;
        ui.begin(scale);
        if let Some(picture) = picture {
            let size = Vec2::new(picture.width() as f32, picture.height() as f32);
            ui.picture(fit(size, window));
        }
        if self.graphics.show_fps {
            let style = Style::new(12.0, Weight::Medium, theme::TEXT);
            let width = ui.width(&self.counter.text, style);
            let back = Rect::new(window.x - width - 28.0, window.y - 36.0, width + 16.0, 24.0);
            ui.fill(back, 6.0, theme::PANEL.with_w(0.75));
            let centre = back.centre();
            let text = &self.counter.text;
            ui.text(text, centre.x, centre.y, Align::Centre, width + 1.0, style);
        }
        ui.draw(device, queue, target, picture, picture.map(|_| Vec4::W));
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

/// Counts how many frames there are in a second.
struct Counter {
    since: Instant,
    frames: u32,
    text: String,
}

impl Counter {
    fn new() -> Self {
        Self {
            since: Instant::now(),
            frames: 0,
            text: "– FPS".to_owned(),
        }
    }

    fn count(&mut self) {
        self.frames += 1;
        let seconds = self.since.elapsed().as_secs_f32();
        if seconds >= 0.5 {
            self.text = format!("{:.0} FPS", self.frames as f32 / seconds);
            self.frames = 0;
            self.since = Instant::now();
        }
    }
}

impl App {
    fn open(&mut self, event_loop: &ActiveEventLoop) -> Result<()> {
        let Some(start) = self.start.take() else {
            return Ok(()); // already open
        };
        let (title, size) = match &start {
            Start::Launcher(_) => (TITLE, LogicalSize::new(1080, 680)),
            Start::Play(play) => (&*play.title, LogicalSize::new(1280, 720)),
        };
        let mut attributes = Window::default_attributes()
            .with_title(title)
            .with_inner_size(size);
        if matches!(start, Start::Launcher(_)) {
            attributes = attributes.with_min_inner_size(LogicalSize::new(860, 480));
        }
        if let Start::Play(play) = &start
            && play.settings.graphics.fullscreen
        {
            attributes = attributes.with_fullscreen(Some(Fullscreen::Borderless(None)));
        }
        let window = event_loop
            .create_window(attributes)
            .context("could not open a window")?;
        let mut display = pollster::block_on(Display::new(event_loop, window))?;
        let ui = Ui::new(&display.device, display.config.format)?;
        let running = match start {
            Start::Launcher(map) => {
                let launcher = Launcher::new(&display, self.proxy.clone(), map);
                Running {
                    display,
                    launcher: Some(launcher),
                    ui,
                    playing: None,
                    changed_vsync: None,
                }
            }
            Start::Play(play) => {
                let Settings { graphics, audio } = play.settings;
                display.set_vsync(graphics.vsync);
                let scene = Scene {
                    renderer: display.renderer(&play.game, graphics.samples)?,
                    stage: play.stage,
                };
                // The renderer takes a moment to set up, so the song must come
                // second.
                let playback = play.song.play(audio)?;
                Running {
                    display,
                    launcher: None,
                    ui,
                    playing: Some(Playing::new(scene, playback, graphics)),
                    changed_vsync: None,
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
                playing.draw(ui, &self.display, &frame.texture, time_ms);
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
            if play {
                self.play()?;
            }
        }
        self.display.window.pre_present_notify();
        self.display.queue.present(frame);
        if let Some(vsync) = self.changed_vsync.take() {
            self.display.set_vsync(vsync);
        }
        self.display.window.request_redraw();
        Ok(())
    }

    /// Plays what is selected in the launcher.
    fn play(&mut self) -> Result<()> {
        if let Some(launcher) = &mut self.launcher {
            let Settings { graphics, audio } = launcher.settings();
            let (scene, song, title) = launcher.start()?;
            match song.play(audio) {
                Ok(playback) => {
                    let window = &self.display.window;
                    window.set_title(&title);
                    if graphics.fullscreen {
                        window.set_fullscreen(Some(Fullscreen::Borderless(None)));
                    }
                    self.changed_vsync = Some(graphics.vsync);
                    self.playing = Some(Playing::new(scene, playback, graphics));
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
            (_, Key::Named(NamedKey::Escape)) if self.playing.is_some() => self.stop(event_loop),
            (Some(launcher), _) if self.playing.is_none() => {
                launcher.key(key, event.text.as_deref());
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
            WindowEvent::HoveredFile(_) => launcher.dragging_file = true,
            WindowEvent::HoveredFileCancelled => launcher.dragging_file = false,
            WindowEvent::DroppedFile(path) => launcher.dropped(&path, &self.display),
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

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let Some(running) = &mut self.running else {
            return;
        };
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => running.display.resize(size),
            WindowEvent::KeyboardInput { event, .. } => running.key(event_loop, &event),
            WindowEvent::RedrawRequested => {
                let result = running.redraw(event_loop);
                self.attempt(event_loop, |_| result);
            }
            event => running.launcher_event(event),
        }
    }
}

/// A window and what is needed to draw to it.
pub struct Display {
    pub window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    /// The kinds of anti-aliasing that can be used, from the least samples to
    /// the most.
    pub sample_counts: Vec<u32>,
}

impl Display {
    async fn new(event_loop: &ActiveEventLoop, window: Window) -> Result<Self> {
        let window = Arc::new(window);
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_with_display_handle(
            Box::new(event_loop.owned_display_handle()),
        ));
        let surface = instance.create_surface(window.clone())?;
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: Some(&surface),
                ..Default::default()
            })
            .await
            .context("could not find a usable GPU")?;
        // Without this, only 1 and 4 samples are allowed.
        let features = wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES;
        let features = adapter.features() & features;
        let descriptor = wgpu::DeviceDescriptor {
            required_features: features,
            ..Default::default()
        };
        let (device, queue) = adapter.request_device(&descriptor).await?;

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
        // Every frame queued up is a frame that the picture is behind by.
        config.desired_maximum_frame_latency = 1;
        surface.configure(&device, &config);

        let sample_counts = if features.is_empty() {
            vec![1, 4]
        } else {
            let features = adapter.get_texture_format_features(config.format);
            features.flags.supported_sample_counts()
        };
        Ok(Self {
            sample_counts,
            window,
            surface,
            config,
            device,
            queue,
        })
    }

    fn resize(&mut self, size: PhysicalSize<u32>) {
        // Minimising a window can resize it to nothing, which isn't allowed.
        if size.width > 0 && size.height > 0 {
            self.config.width = size.width;
            self.config.height = size.height;
            self.surface.configure(&self.device, &self.config);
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
            self.surface.configure(&self.device, &self.config);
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
                self.surface.configure(&self.device, &self.config);
                Ok(None)
            }
            CurrentSurfaceTexture::Lost | CurrentSurfaceTexture::Validation => {
                bail!("lost the connection to the window or GPU")
            }
        }
    }

    /// Makes a renderer for this window, and for pictures from `picture`. If
    /// the GPU can't do that many samples then it uses fewer.
    pub fn renderer(&self, game: &Game, samples: u32) -> Result<Renderer> {
        let mut usable = self.sample_counts.iter().copied();
        let samples = usable.rfind(|&count| count <= samples).unwrap_or(1);
        let format = self.config.format;
        Renderer::new(&self.device, &self.queue, format, samples, game)
    }

    /// Makes something to draw to that can then be shown in the launcher.
    pub fn picture(&self, width: u32, height: u32) -> wgpu::Texture {
        self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("picture"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.config.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            texture_binding_view_dimension: None,
            view_formats: &[],
        })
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
        assert!((199.0..230.0).contains(&ms), "took {ms} ms");
    }
}
