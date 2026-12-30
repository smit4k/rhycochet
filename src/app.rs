//! The window, which shows the launcher or a map being played.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use glam::Vec2;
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
use crate::launcher::{Launcher, Message};
use crate::map::Map;
use crate::render::{Renderer, Stage};
use crate::ui::Ui;

const TITLE: &str = "rhycochet";

/// Opens the launcher, optionally with a map already selected.
pub fn launch(map: Option<PathBuf>) -> Result<()> {
    run(Start::Launcher(map))
}

/// Plays the map in a window until it ends or the window is closed.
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
    launcher: Option<(Launcher, Ui)>,
    playing: Option<(Scene, Playback)>,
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
        let window = event_loop
            .create_window(attributes)
            .context("could not open a window")?;
        let display = pollster::block_on(Display::new(event_loop, window))?;
        let running = match start {
            Start::Launcher(map) => {
                let ui = Ui::new(&display.device, display.config.format)?;
                let launcher = Launcher::new(&display, self.proxy.clone(), map);
                Running {
                    display,
                    launcher: Some((launcher, ui)),
                    playing: None,
                }
            }
            Start::Play(play) => {
                let scene = Scene {
                    renderer: display.renderer(&play.game)?,
                    stage: play.stage,
                };
                // The renderer takes a moment to set up, so the song must come
                // second.
                let playback = play.song.play()?;
                Running {
                    display,
                    launcher: None,
                    playing: Some((scene, playback)),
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
        let Some(frame) = self.display.next_frame()? else {
            // Drawing is what normally limits how often we get here.
            std::thread::sleep(Duration::from_millis(10));
            self.display.window.request_redraw();
            return Ok(());
        };
        // Getting a frame can wait for the screen, so check the time after.
        if let Some((scene, playback)) = &mut self.playing {
            let time_ms = playback.time_ms();
            if time_ms >= scene.stage.length_ms() {
                self.stop(event_loop);
            } else {
                scene.renderer.draw(
                    &self.display.device,
                    &self.display.queue,
                    &frame.texture,
                    &scene.stage,
                    time_ms,
                );
            }
        } else if let Some((launcher, ui)) = &mut self.launcher {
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
        self.display.window.request_redraw();
        Ok(())
    }

    /// Plays what is selected in the launcher.
    fn play(&mut self) -> Result<()> {
        if let Some((launcher, _)) = &mut self.launcher {
            let (scene, song, title) = launcher.start()?;
            match song.play() {
                Ok(playback) => {
                    self.display.window.set_title(&title);
                    self.playing = Some((scene, playback));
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
            (Some((scene, _)), Some((launcher, _))) => {
                launcher.finished(scene, Ok(()));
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
            (Some((launcher, _)), _) if self.playing.is_none() => {
                launcher.key(key, event.text.as_deref());
            }
            _ => {}
        }
    }

    /// Handles what only matters to the launcher.
    fn launcher_event(&mut self, event: WindowEvent) {
        let scale = self.display.window.scale_factor();
        let Some((launcher, ui)) = &mut self.launcher else {
            return;
        };
        let mouse = &mut ui.mouse;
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
            && let Some((launcher, _)) = &mut running.launcher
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
        let (device, queue) = adapter.request_device(&Default::default()).await?;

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

        Ok(Self {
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

    /// Makes a renderer for this window, and for pictures from `picture`.
    pub fn renderer(&self, game: &Game) -> Result<Renderer> {
        Renderer::new(&self.device, &self.queue, self.config.format, game)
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
