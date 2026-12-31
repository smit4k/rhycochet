//! Saves a map being played as a video. Every frame is drawn at the exact time
//! it is for, however long that takes, and ffmpeg turns them into an MP4.

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{ChildStdin, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, Result, anyhow, bail};

use crate::audio::{LEAD_IN, Song};
use crate::changes::format_length;
use crate::discord::Status;
use crate::game::Game;
use crate::gpu::Gpu;
use crate::launcher::SavedRecording;
use crate::map::Map;
use crate::render::{Performance, Scene, Stage};
use crate::settings::{Encoder, Quality, Video};

/// How many frames can be on their way back from the GPU, so that it always has
/// something to do.
const FRAMES_IN_FLIGHT: usize = 3;

pub struct Recording {
    pub scene: Scene,
    pub song: Song,
    pub video: Video,
    pub ffmpeg: PathBuf,
    /// Where to save it. Anything there already is replaced.
    pub output: PathBuf,
}

/// How far a recording has got, for other threads to see.
pub struct Progress {
    pub frames: u32,
    pub done: AtomicU32,
    /// Set this to stop early, and keep nothing.
    pub cancelled: AtomicBool,
}

/// Gets a map ready to be recorded.
pub fn prepare(
    gpu: &Gpu,
    map: Map,
    performance: Performance,
    game: &Game,
    show_hud: bool,
    saved: &SavedRecording,
) -> Result<(Scene, Song)> {
    let changes = performance.changes;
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
    stage.show_hud = show_hud;
    let song = song.changed(&changes);
    let song = song.with_hits(stage.cues(), &game.sounds(), saved.hit_volume);
    let renderer = gpu.renderer(game, saved.samples)?;
    Ok((Scene { renderer, stage }, song))
}

impl Recording {
    pub fn progress(&self) -> Progress {
        let length_ms = lead_in_ms() + self.scene.stage.length_ms();
        Progress {
            frames: (length_ms / 1000.0 * f64::from(self.video.fps)).ceil() as u32,
            done: AtomicU32::new(0),
            cancelled: AtomicBool::new(false),
        }
    }

    /// Returns whether it was finished, rather than cancelled.
    pub fn run(mut self, gpu: &Gpu, progress: &Progress) -> Result<bool> {
        let folder = self.output.parent().unwrap_or(Path::new(""));
        std::fs::create_dir_all(folder)
            .with_context(|| format!("could not make the folder {}", folder.display()))?;
        // These are deleted however this ends.
        let video = Temporary(self.output.with_extension("part.mp4"));
        let sound = Temporary(std::env::temp_dir().join(format!(
            "rhycochet-{}-{}.pcm",
            std::process::id(),
            std::time::UNIX_EPOCH.elapsed().unwrap_or_default().as_nanos(),
        )));
        let seconds = f64::from(progress.frames) / f64::from(self.video.fps);
        let sample_rate = self
            .song
            .write_samples(&sound.0, seconds)
            .context("could not save the song for ffmpeg")?;

        let mut command = self.command(gpu.format, sample_rate.map(|rate| (rate, &*sound.0)))?;
        command.arg(&video.0);
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .context("could not start ffmpeg")?;
        let mut stderr = child.stderr.take().context("ffmpeg has no output")?;
        let messages = std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = stderr.read_to_end(&mut bytes);
            String::from_utf8_lossy(&bytes).into_owned()
        });
        let input = child.stdin.take().context("ffmpeg has no input")?;
        // This closes its input, which is how ffmpeg knows that was all.
        let drawn = self.draw(gpu, progress, input);
        if progress.cancelled.load(Ordering::Relaxed) {
            // There is no use in waiting for it to finish the file.
            let _ = child.kill();
        }
        let status = child.wait().context("ffmpeg didn't finish")?;
        let messages = messages.join().unwrap_or_default();
        if progress.cancelled.load(Ordering::Relaxed) {
            return Ok(false);
        }
        // If ffmpeg fails then so does writing to it, but only it knows why.
        if !status.success() {
            let reason = messages.lines().rfind(|line| !line.trim().is_empty());
            bail!("ffmpeg failed: {}", reason.unwrap_or("it didn't say why"));
        }
        drawn?;
        std::fs::rename(&video.0, &self.output)
            .with_context(|| format!("could not save {}", self.output.display()))?;
        Ok(true)
    }

    /// Everything but what to save it as. `sound` is the sample rate of a file,
    /// and where it is.
    fn command(&self, format: wgpu::TextureFormat, sound: Option<(u32, &Path)>) -> Result<Command> {
        let [width, height] = self.video.resolution;
        let pixels = match format {
            wgpu::TextureFormat::Rgba8Unorm => "rgba",
            wgpu::TextureFormat::Bgra8Unorm => "bgra",
            _ => bail!("can't record from {format:?}"),
        };
        let mut command = quiet(&self.ffmpeg);
        command
            .args(["-y", "-f", "rawvideo", "-pix_fmt", pixels])
            .args(["-video_size", &format!("{width}x{height}")])
            .args(["-framerate", &self.video.fps.to_string(), "-i", "pipe:0"]);
        if let Some((rate, path)) = sound {
            command
                .args(["-f", "f32le", "-ar", &rate.to_string(), "-ac", "2", "-i"])
                .arg(path)
                .args(["-c:a", "aac", "-b:a", "320k"]);
        }
        // What most players expect of a video, and it has to say so or some will
        // get the colours slightly wrong.
        command
            .args([
                "-vf",
                "scale=out_color_matrix=bt709:out_range=tv,format=yuv420p,setparams=range=tv:\
                 colorspace=bt709:color_primaries=bt709:color_trc=bt709",
            ])
            .args(["-colorspace", "bt709", "-color_primaries", "bt709"])
            .args(["-color_trc", "bt709", "-color_range", "tv"]);
        command.args(match self.video.encoder {
            Encoder::Cpu => encoder_arguments("libx264", self.video.quality),
            Encoder::Gpu => {
                let encoder = gpu_encoder(&self.ffmpeg)?;
                encoder_arguments(encoder, self.video.quality)
            }
        });
        // So that it can start playing before all of it is downloaded.
        command.args(["-movflags", "+faststart", "-f", "mp4"]);
        Ok(command)
    }

    fn draw(&mut self, gpu: &Gpu, progress: &Progress, mut input: ChildStdin) -> Result<()> {
        let [width, height] = self.video.resolution;
        let picture = gpu.picture(width, height);
        let mut free: Vec<_> = (0..FRAMES_IN_FLIGHT)
            .map(|_| Readback::new(gpu, width, height))
            .collect();
        let mut busy = VecDeque::new();
        let Scene { renderer, stage } = &mut self.scene;
        for frame in 0..progress.frames {
            if progress.cancelled.load(Ordering::Relaxed) {
                break;
            }
            let readback = match free.pop() {
                Some(readback) => readback,
                None => {
                    let (readback, ready) = busy.pop_front().context("no frames to wait for")?;
                    finish(gpu, &readback, &ready, &mut input)?;
                    progress.done.fetch_add(1, Ordering::Relaxed);
                    readback
                }
            };
            let time_ms = f64::from(frame) * 1000.0 / f64::from(self.video.fps) - lead_in_ms();
            let (device, queue) = (&gpu.device, &gpu.queue);
            let mut encoder = device.create_command_encoder(&Default::default());
            renderer.draw(device, queue, &mut encoder, &picture, stage, time_ms);
            let ready = readback.start(gpu, encoder, &picture);
            busy.push_back((readback, ready));
        }
        for (readback, ready) in busy {
            finish(gpu, &readback, &ready, &mut input)?;
            progress.done.fetch_add(1, Ordering::Relaxed);
        }
        Ok(())
    }
}

fn lead_in_ms() -> f64 {
    LEAD_IN.as_secs_f64() * 1000.0
}

/// A recording being made on another thread. It is cancelled if this is dropped.
pub struct Job {
    pub title: String,
    pub output: PathBuf,
    progress: Arc<Progress>,
    started: Instant,
    /// Taken when it has finished.
    thread: Option<JoinHandle<Result<bool>>>,
}

impl Job {
    pub fn start(recording: Recording, title: String, gpu: Gpu) -> Self {
        let progress = Arc::new(recording.progress());
        let output = recording.output.clone();
        let for_thread = progress.clone();
        Self {
            title,
            output,
            progress,
            started: Instant::now(),
            thread: Some(std::thread::spawn(move || recording.run(&gpu, &for_thread))),
        }
    }

    pub fn cancel(&self) {
        self.progress.cancelled.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.progress.cancelled.load(Ordering::Relaxed)
    }

    /// How much is done, from 0 to 1.
    pub fn part(&self) -> f32 {
        let done = self.progress.done.load(Ordering::Relaxed);
        done as f32 / self.progress.frames.max(1) as f32
    }

    /// How long the rest should take, once there is enough to tell.
    pub fn time_left(&self) -> Option<Duration> {
        let elapsed = self.started.elapsed();
        let part = self.part();
        (elapsed > Duration::from_secs(1) && part > 0.0)
            .then(|| elapsed.mul_f32((1.0 - part) / part))
    }

    /// What to show on Discord.
    pub(crate) fn status(&self) -> Status {
        // It starts slowly, which makes for a bad guess that would stay there for
        // a while. Finishing the file also takes an unknown amount of time.
        let can_tell = self.started.elapsed() > Duration::from_secs(5) && self.part() < 1.0;
        let left = self.time_left().filter(|_| can_tell);
        Status::Recording {
            title: self.title.clone(),
            ends: left.map(|left| SystemTime::now() + left),
        }
    }

    /// How it is going, as a line of text that is up to `width` wide.
    pub fn describe(&self, width: usize) -> String {
        const MAX_BAR: usize = 40;
        let part = self.part();
        let done = self.progress.done.load(Ordering::Relaxed);
        let fps = f64::from(done) / self.started.elapsed().as_secs_f64().max(0.001);
        let left = match self.time_left() {
            // ffmpeg still has to finish the file.
            _ if part >= 1.0 => "finishing".to_owned(),
            Some(left) => format!("{} left", format_length(left.as_millis() as u32)),
            None => String::new(),
        };
        let percent = (part * 100.0) as u32;
        let text = format!("{percent:>3}%  {fps:>4.0} FPS  {left:<10}");
        let bar = bar(part, width.saturating_sub(text.len() + 2).min(MAX_BAR));
        format!("{bar}  {text}").chars().take(width).collect()
    }

    /// Once it has ended, returns whether it was finished rather than cancelled.
    pub fn result(&mut self) -> Option<Result<bool>> {
        let thread = self.thread.take_if(|thread| thread.is_finished())?;
        let result = thread.join();
        Some(result.unwrap_or_else(|_| Err(anyhow!("something went wrong while recording"))))
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancel();
        if let Some(thread) = self.thread.take() {
            // It deletes what it made so far.
            let _ = thread.join();
        }
    }
}

/// Is as full as `part`, which is from 0 to 1.
fn bar(part: f32, width: usize) -> String {
    let full = ((part * width as f32) as usize).min(width);
    "█".repeat(full) + &"░".repeat(width - full)
}

/// Somewhere to copy a frame to that we can read.
struct Readback {
    buffer: wgpu::Buffer,
    /// How long rows are, and how far apart as the GPU needs them to be.
    row: usize,
    stride: usize,
}

type Ready = Receiver<Result<(), wgpu::BufferAsyncError>>;

impl Readback {
    fn new(gpu: &Gpu, width: u32, height: u32) -> Self {
        let row = width * 4;
        let stride = row.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        Self {
            buffer: gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("readback"),
                size: u64::from(stride) * u64::from(height),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            }),
            row: row as usize,
            stride: stride as usize,
        }
    }

    /// Submits `encoder`, and then copies what it drew.
    fn start(
        &self,
        gpu: &Gpu,
        mut encoder: wgpu::CommandEncoder,
        picture: &wgpu::Texture,
    ) -> Ready {
        encoder.copy_texture_to_buffer(
            picture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &self.buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(self.stride as u32),
                    rows_per_image: None,
                },
            },
            picture.size(),
        );
        gpu.queue.submit([encoder.finish()]);
        let (sender, ready) = channel();
        self.buffer
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                // Nothing is waiting for it if the recording has failed.
                let _ = sender.send(result);
            });
        ready
    }
}

/// Waits for a frame, and sends it to ffmpeg.
fn finish(gpu: &Gpu, readback: &Readback, ready: &Ready, input: &mut ChildStdin) -> Result<()> {
    // The window could be waiting on the GPU too, and be told instead of us, so
    // what matters is whether this frame is ready.
    let result = loop {
        if let Ok(result) = ready.try_recv() {
            break result;
        }
        gpu.device.poll(wgpu::PollType::wait_indefinitely())?;
        if let Ok(result) = ready.recv_timeout(Duration::from_millis(1)) {
            break result;
        }
    };
    result.context("could not read a frame back from the GPU")?;
    let bytes = readback.buffer.slice(..).get_mapped_range()?;
    let written = if readback.row == readback.stride {
        input.write_all(&bytes)
    } else {
        let mut rows = bytes.chunks(readback.stride);
        rows.try_for_each(|row| input.write_all(&row[..readback.row]))
    };
    drop(bytes);
    readback.buffer.unmap();
    written.context("ffmpeg stopped early")
}

/// A file that is deleted when this is dropped, if it is still there.
struct Temporary(PathBuf);

impl Drop for Temporary {
    fn drop(&mut self) {
        // ffmpeg can take a moment to let go of it.
        for _ in 0..40 {
            if std::fs::remove_file(&self.0).is_ok() || !self.0.exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

/// Lower levels are better. The same one means something different to each
/// encoder, so high quality is about what danser-go uses for them by default.
fn encoder_arguments(encoder: &'static str, quality: Quality) -> Vec<&'static str> {
    let [low, medium, high] = match encoder {
        "h264_nvenc" => ["28", "25", "22"],
        "h264_amf" => ["26", "23", "20"],
        _ => ["23", "18", "14"],
    };
    let level = match quality {
        Quality::Low => low,
        Quality::Medium => medium,
        Quality::High => high,
    };
    let mut arguments = vec!["-c:v", encoder];
    arguments.extend(match encoder {
        "h264_nvenc" => vec!["-preset", "p7", "-rc", "vbr", "-cq", level, "-b:v", "0"],
        "h264_amf" => vec![
            "-quality", "quality", "-rc", "cqp", "-qp_i", level, "-qp_p", level, "-qp_b", level,
        ],
        "h264_qsv" => vec!["-preset", "slower", "-global_quality", level],
        _ => vec!["-preset", "faster", "-crf", level],
    });
    arguments
}

/// Finds an encoder that works on this computer. ffmpeg has all of them, whether
/// or not there is the right GPU.
fn gpu_encoder(ffmpeg: &Path) -> Result<&'static str> {
    for encoder in ["h264_nvenc", "h264_amf", "h264_qsv"] {
        let status = quiet(ffmpeg)
            .args(["-f", "lavfi", "-i", "color=size=640x360:rate=30"])
            .args(["-frames:v", "1", "-pix_fmt", "yuv420p", "-c:v", encoder])
            .args(["-f", "null", "-"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .context("could not start ffmpeg")?;
        if status.success() {
            return Ok(encoder);
        }
    }
    bail!("this GPU can't make videos; set the encoder to CPU instead")
}

/// ffmpeg, only saying what goes wrong, and without a console of its own.
fn quiet(ffmpeg: &Path) -> Command {
    let mut command = Command::new(ffmpeg);
    command.args(["-hide_banner", "-loglevel", "error"]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

/// Looks for ffmpeg next to us, and then everywhere that programs are.
pub fn find_ffmpeg() -> Option<PathBuf> {
    let ours = std::env::current_exe().ok();
    let ours = ours.and_then(|path| Some(path.parent()?.to_owned()));
    let path = std::env::var_os("PATH").unwrap_or_default();
    // Installers can leave a stray quote in it, which hides everything after.
    let path = path.to_string_lossy().replace('"', "");
    let name = format!("ffmpeg{}", std::env::consts::EXE_SUFFIX);
    ours.into_iter()
        .chain(std::env::split_paths(&path).filter(|folder| folder.is_absolute()))
        .map(|folder| folder.join(&name))
        .find(|path| path.is_file())
}

/// Opens the folder that a file is in, with it selected.
pub fn show_in_folder(path: &Path) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // It has its own rules for quotes.
        let argument = format!("/select,\"{}\"", path.display());
        let _ = Command::new("explorer").raw_arg(argument).spawn();
    }
    #[cfg(not(windows))]
    if let Some(folder) = path.parent() {
        let _ = Command::new("xdg-open").arg(folder).spawn();
    }
}

/// Where videos go unless something else is chosen.
pub fn default_folder() -> PathBuf {
    let videos = None;
    // The user can have moved it.
    #[cfg(windows)]
    let videos = videos.or_else(|| {
        let key = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Shell Folders";
        let key = windows_registry::CURRENT_USER.open(key).ok()?;
        key.get_string("My Video").ok().map(PathBuf::from)
    });
    let videos = videos.or_else(|| Some(std::env::home_dir()?.join("Videos")));
    videos.unwrap_or_default().join("rhycochet")
}

/// Somewhere in a folder to save a video of a map, that nothing is using.
pub fn output_in(folder: &Path, title: &str) -> PathBuf {
    const MAX_LENGTH: usize = 120;
    let allowed = |c: char| !c.is_control() && !"<>:\"/\\|?*".contains(c);
    let name: String = title.chars().filter(|&c| allowed(c)).collect();
    let name: String = name.trim().chars().take(MAX_LENGTH).collect();
    // Windows doesn't allow names to end with these.
    let name = match name.trim_end_matches(['.', ' ']) {
        "" => "map",
        name => name,
    };
    let first = folder.join(format!("{name}.mp4"));
    let others = (2..).map(|i| folder.join(format!("{name} ({i}).mp4")));
    let mut paths = std::iter::once(first).chain(others);
    paths.find(|path| !path.exists()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bars_are_always_as_wide() {
        assert_eq!(bar(0.0, 4), "░░░░");
        assert_eq!(bar(0.55, 4), "██░░");
        assert_eq!(bar(1.0, 4), "████");
        assert_eq!(bar(0.5, 0), "");
    }

    #[test]
    fn names_are_allowed_and_not_taken() {
        let folder = std::env::temp_dir().join(format!("rhycochet-names-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let name = |title: &str| {
            let path = output_in(&folder, title);
            path.file_name().unwrap().to_string_lossy().into_owned()
        };
        assert_eq!(name("AC/DC - What? (feat. X)"), "ACDC - What (feat. X).mp4");
        assert_eq!(name("???"), "map.mp4");
        assert_eq!(name("Wait..."), "Wait.mp4");
        std::fs::write(folder.join("a.mp4"), "").unwrap();
        std::fs::write(folder.join("a (2).mp4"), "").unwrap();
        assert_eq!(name("a"), "a (3).mp4");
        std::fs::remove_dir_all(folder).unwrap();
    }
}
