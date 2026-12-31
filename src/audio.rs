//! Audio playback, and the clock that keeps the picture in time with it.

mod hits;

use std::fs::File;
use std::io::{BufWriter, Cursor, Write};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use kira::sound::PlaybackState;
use kira::sound::static_sound::{StaticSoundData, StaticSoundHandle};
use kira::{AudioManager, AudioManagerSettings, Decibels, Easing, Frame, StartTime, Tween};
use signalsmith_stretch_rust::Stretcher;

use crate::changes::Changes;
use crate::settings::Audio;

pub use hits::{Sound, Sounds};

/// Time between playback starting and the song starting, the same as in
/// the open-source client by default.
pub const LEAD_IN: Duration = Duration::from_millis(1500);

/// How far the position kira reports is ahead of what can be heard. It is that
/// of the samples being handed to the system, which are then buffered for a
/// while. kira doesn't tell us how long, so this was measured
/// by recording the output on Windows with its default buffer size. Wireless
/// headphones add a delay of their own, which this doesn't include.
const OUTPUT_LATENCY_MS: f64 = 28.0;

/// How long the song takes to fade in and out if it doesn't start or end where
/// it normally does.
const FADE_IN_MS: f64 = 10.0;
const FADE_OUT_MS: f64 = 500.0;

/// How long a preview takes to fade in and out, which is short enough for one
/// to turn into the next.
const PREVIEW_FADE: Tween = Tween {
    start_time: StartTime::Immediate,
    duration: Duration::from_millis(200),
    easing: Easing::Linear,
};

/// A song that is decoded and ready to play. Copies share the same samples.
#[derive(Clone)]
pub struct Song(Option<StaticSoundData>);

impl Song {
    /// Without any audio, playback is silent but otherwise works the same.
    pub fn decode(audio: Option<Vec<u8>>) -> Result<Self> {
        audio
            .map(|bytes| StaticSoundData::from_cursor(Cursor::new(bytes)))
            .transpose()
            .map(Self)
            .context("could not decode the map's audio")
    }

    pub fn duration_ms(&self) -> f64 {
        self.0
            .as_ref()
            .map_or(0.0, |sound| sound.duration().as_secs_f64() * 1000.0)
    }

    /// The part of the song that is played, at its speed and pitch. Unless they
    /// are the same as each other, this takes a while.
    pub fn changed(&self, changes: &Changes) -> Self {
        let changed = self.changed_while(changes, || true);
        changed.unwrap_or_else(|| self.clone())
    }

    /// The same, but gives up once it isn't wanted any more.
    pub fn changed_while(&self, changes: &Changes, wanted: impl Fn() -> bool) -> Option<Self> {
        let Some(sound) = &self.0 else {
            return Some(self.clone());
        };
        if changes.of_song() == Changes::default() {
            return Some(self.clone());
        }
        let rate = f64::from(sound.sample_rate);
        let index = |ms: u32| {
            let index = (f64::from(ms) / 1000.0 * rate).round() as usize;
            index.min(sound.frames.len())
        };
        let start = index(changes.start_ms);
        let end = changes.end_ms.map_or(sound.frames.len(), index).max(start);
        let part = &sound.frames[start..end];

        // Playing it faster also makes it higher, so only the difference is
        // left to be made up for.
        let pitch = f64::from(changes.pitch);
        let tempo = f64::from(changes.speed) / pitch;
        let mut frames = if (tempo - 1.0).abs() < 1e-4 {
            part.to_vec()
        } else {
            stretch(part, sound.sample_rate, tempo, wanted)?
        };
        let sample_rate = (rate * pitch).round() as u32;
        let fade = |ms: f64| (ms / 1000.0 * f64::from(sample_rate)).max(1.0);
        if start > 0 {
            for (i, frame) in frames
                .iter_mut()
                .enumerate()
                .take(fade(FADE_IN_MS) as usize)
            {
                *frame *= (i as f64 / fade(FADE_IN_MS)) as f32;
            }
        }
        if end < sound.frames.len() {
            let last = frames.iter_mut().rev().enumerate();
            for (i, frame) in last.take(fade(FADE_OUT_MS) as usize) {
                *frame *= (i as f64 / fade(FADE_OUT_MS)) as f32;
            }
        }
        Some(Self(Some(StaticSoundData {
            sample_rate,
            frames: Arc::from(frames),
            ..sound.clone()
        })))
    }

    /// Saves the sound of a video as pairs of 32-bit floats, starting with the
    /// lead-in. Returns the sample rate, or `None` if there isn't any sound.
    pub fn write_samples(&self, path: &Path, seconds: f64) -> std::io::Result<Option<u32>> {
        let Some(sound) = &self.0 else {
            return Ok(None);
        };
        let samples = |seconds: f64| (seconds * f64::from(sound.sample_rate)).round() as usize;
        let lead_in = std::iter::repeat_n(&Frame::ZERO, samples(LEAD_IN.as_secs_f64()));
        let end = std::iter::repeat(&Frame::ZERO);
        let all = lead_in.chain(&*sound.frames).chain(end);
        let mut file = BufWriter::new(File::create(path)?);
        for frame in all.take(samples(seconds)) {
            file.write_all(&frame.left.to_le_bytes())?;
            file.write_all(&frame.right.to_le_bytes())?;
        }
        file.flush()?;
        Ok(Some(sound.sample_rate))
    }

    /// Starts playing on the default output device.
    pub fn play(self, settings: Audio) -> Result<Playback> {
        let sound = match self.0 {
            Some(data) => {
                let mut manager = open_output()?;
                let handle = manager
                    .play(data.start_time(LEAD_IN).volume(decibels(settings.volume)))
                    .context("could not play the map's audio")?;
                Some((manager, handle))
            }
            None => None,
        };
        Ok(Playback {
            sound,
            clock: Clock::new(-LEAD_IN.as_secs_f64() * 1000.0),
            last_update: Instant::now(),
            offset_ms: settings.offset_ms.into(),
        })
    }
}

fn open_output() -> Result<AudioManager> {
    AudioManager::new(AudioManagerSettings::default())
        .context("could not open an audio output device")
}

/// Makes a sound shorter by `tempo`, without changing its pitch.
fn stretch(
    frames: &[Frame],
    sample_rate: u32,
    tempo: f64,
    wanted: impl Fn() -> bool,
) -> Option<Vec<Frame>> {
    const BLOCK: usize = 4096;
    let mut stretcher = Stretcher::from_default_preset(2, sample_rate);
    // What comes out is behind what goes in, so it is given a head start and
    // the first of the output is from before the sound.
    let (ahead, behind) = (stretcher.input_latency(), stretcher.output_latency());
    let samples = |from: usize, to: usize| -> [Vec<f32>; 2] {
        let frame = |i| frames.get(i).copied().unwrap_or(Frame::ZERO);
        [
            (from..to).map(|i| frame(i).left).collect(),
            (from..to).map(|i| frame(i).right).collect(),
        ]
    };
    let [left, right] = samples(0, ahead);
    stretcher.seek_with_rate(&[&left, &right], tempo);

    let length = (frames.len() as f64 / tempo).round() as usize + behind;
    let mut stretched = Vec::with_capacity(length);
    let input = |output: usize| ahead + (output as f64 * tempo).round() as usize;
    for start in (0..length).step_by(BLOCK) {
        if !wanted() {
            return None;
        }
        let end = (start + BLOCK).min(length);
        let [left, right] = samples(input(start), input(end));
        let mut output = [vec![0.0; end - start], vec![0.0; end - start]];
        let [out_left, out_right] = &mut output;
        stretcher.process(&[&left, &right], &mut [out_left, out_right]);
        let pairs = output[0].iter().zip(&output[1]);
        stretched.extend(pairs.map(|(&left, &right)| Frame::new(limit(left), limit(right))));
    }
    stretched.drain(..behind);
    Some(stretched)
}

/// Stretching makes some peaks louder than can be played, which are rounded off
/// as cutting them off can be heard.
fn limit(sample: f32) -> f32 {
    const KNEE: f32 = 0.9;
    let over = sample.abs() - KNEE;
    if over > 0.0 {
        (KNEE + (1.0 - KNEE) * (over / (1.0 - KNEE)).tanh()).copysign(sample)
    } else {
        sample
    }
}

fn decibels(volume: f32) -> Decibels {
    Decibels((20.0 * volume.log10()).max(Decibels::SILENCE.0))
}

pub struct Playback {
    /// The manager is only here because dropping it stops the sound.
    sound: Option<(AudioManager, StaticSoundHandle)>,
    clock: Clock,
    last_update: Instant,
    /// How far what is shown is behind the clock.
    offset_ms: f64,
}

impl Playback {
    /// The position in the song to show. Negative during the lead-in, and
    /// keeps counting after the song ends.
    pub fn time_ms(&mut self) -> f64 {
        let now = Instant::now();
        let elapsed_ms = (now - self.last_update).as_secs_f64() * 1000.0;
        self.last_update = now;
        let time_ms = self.clock.advance(elapsed_ms, self.audio_position_ms());
        // There is nothing to show from before the lead-in.
        (time_ms - self.offset_ms).max(-LEAD_IN.as_secs_f64() * 1000.0)
    }

    /// `None` when there is no audio to follow: in the lead-in, after the end,
    /// or if the map is silent.
    fn audio_position_ms(&self) -> Option<f64> {
        let (_, handle) = self.sound.as_ref()?;
        heard_ms(handle)
    }
}

/// The position in a sound that can be heard, or `None` if it isn't playing.
fn heard_ms(handle: &StaticSoundHandle) -> Option<f64> {
    let position_ms = handle.position() * 1000.0;
    (handle.state() == PlaybackState::Playing && position_ms > 0.0)
        .then_some(position_ms - OUTPUT_LATENCY_MS)
}

/// Plays the song of whatever is selected in the launcher, along with its
/// picture.
#[derive(Default)]
pub struct Preview {
    /// Opened when it is first needed, as that takes a moment.
    manager: Option<AudioManager>,
    /// Whether playing didn't work, which isn't tried again until the next
    /// time that something is played.
    failed: bool,
    playing: Option<Previewed>,
}

struct Previewed {
    /// Only to know which it is.
    frames: Arc<[Frame]>,
    handle: StaticSoundHandle,
    volume: f32,
    clock: Clock,
    last_update: Instant,
}

impl Preview {
    /// Has to be called for every frame that has a song, which starts from
    /// wherever the picture is. Returns the time that the picture should be at
    /// to stay with it.
    pub fn follow(&mut self, song: &Song, picture_ms: f64, settings: Audio) -> f64 {
        let Some(sound) = &song.0 else {
            self.stop();
            return picture_ms;
        };
        let offset_ms = f64::from(settings.offset_ms);
        let time_ms = picture_ms + offset_ms;
        let now = Instant::now();
        if let Some(playing) = &mut self.playing
            && Arc::ptr_eq(&playing.frames, &sound.frames)
        {
            let elapsed_ms = (now - playing.last_update).as_secs_f64() * 1000.0;
            // Otherwise the picture went somewhere else, such as to the start.
            if !playing.clock.is_away_from(time_ms - elapsed_ms) {
                playing.last_update = now;
                if playing.volume != settings.volume {
                    playing.volume = settings.volume;
                    let volume = decibels(settings.volume);
                    playing.handle.set_volume(volume, Tween::default());
                }
                let heard_ms = heard_ms(&playing.handle);
                return playing.clock.advance(elapsed_ms, heard_ms) - offset_ms;
            }
        }
        self.fade_out();
        if !self.failed {
            self.playing = self.start(sound, time_ms, settings.volume);
            self.failed = self.playing.is_none();
        }
        picture_ms
    }

    /// `None` if there is nothing to play it with. The map can still be seen,
    /// and watching it says what is wrong.
    fn start(&mut self, sound: &StaticSoundData, time_ms: f64, volume: f32) -> Option<Previewed> {
        if self.manager.is_none() {
            self.manager = open_output().ok();
        }
        let from_ms = time_ms + OUTPUT_LATENCY_MS;
        let seconds = |ms: f64| ms.max(0.0) / 1000.0;
        let data = sound
            .start_time(Duration::from_secs_f64(seconds(-from_ms)))
            .start_position(seconds(from_ms))
            .volume(decibels(volume))
            .fade_in_tween((from_ms > 0.0).then_some(PREVIEW_FADE));
        Some(Previewed {
            frames: sound.frames.clone(),
            handle: self.manager.as_mut()?.play(data).ok()?,
            volume,
            clock: Clock::new(time_ms),
            last_update: Instant::now(),
        })
    }

    pub fn stop(&mut self) {
        self.fade_out();
        self.failed = false;
    }

    fn fade_out(&mut self) {
        if let Some(mut playing) = self.playing.take() {
            playing.handle.stop(PREVIEW_FADE);
        }
    }
}

/// Follows the audio position smoothly.
///
/// The audio position is what we must stay in time with, but it only moves
/// when the device asks for more samples, typically every 10 ms. Using it
/// directly would make motion judder, so we count time ourselves and keep
/// pulling the count towards the audio.
struct Clock {
    time_ms: f64,
}

impl Clock {
    /// Errors past this are a real jump, such as a stall, not jitter.
    const MAX_DRIFT_MS: f64 = 50.0;
    /// How long it takes to correct most (1 - 1/e) of an error.
    const CORRECTION_MS: f64 = 250.0;

    fn new(time_ms: f64) -> Self {
        Self { time_ms }
    }

    fn is_away_from(&self, time_ms: f64) -> bool {
        (self.time_ms - time_ms).abs() > Self::MAX_DRIFT_MS
    }

    fn advance(&mut self, elapsed_ms: f64, audio_ms: Option<f64>) -> f64 {
        self.time_ms += elapsed_ms;
        if let Some(audio_ms) = audio_ms {
            let error = audio_ms - self.time_ms;
            if error.abs() > Self::MAX_DRIFT_MS {
                self.time_ms = audio_ms;
            } else {
                self.time_ms += error * (1.0 - (-elapsed_ms / Self::CORRECTION_MS).exp());
            }
        }
        self.time_ms
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME_MS: f64 = 1000.0 / 144.0;

    /// What the audio position looks like if updated every 10 ms.
    fn stepped(time_ms: f64) -> f64 {
        (time_ms / 10.0).floor() * 10.0
    }

    #[test]
    fn follows_a_stepped_position_smoothly() {
        let mut clock = Clock::new(0.0);
        // The audio device's clock runs 0.1% fast, and starts 30 ms ahead.
        let audio = |frame: i32| 30.0 + f64::from(frame) * FRAME_MS * 1.001;
        let mut previous = 0.0;
        for frame in 1..20_000 {
            let time = clock.advance(FRAME_MS, Some(stepped(audio(frame))));
            let step = time - previous;
            assert!(
                (step - FRAME_MS).abs() < 1.0,
                "frame {frame} moved {step} ms"
            );
            if frame > 300 {
                // The position is out of date by half a step on average.
                let error = time - audio(frame);
                assert!(
                    (error + 5.0).abs() < 1.0,
                    "frame {frame} is off by {error} ms"
                );
            }
            previous = time;
        }
    }

    /// A 440 Hz tone with a click every half a second, but not at the start.
    fn song() -> Song {
        const RATE: u32 = 44_100;
        let frames = (0..RATE * 6).map(|i| {
            let tone = (i as f32 * 440.0 / RATE as f32 * std::f32::consts::TAU).sin() * 0.1;
            let click = i % (RATE / 2) < 20 && i > RATE / 4;
            Frame::from_mono(if click { 0.8 } else { tone })
        });
        Song(Some(StaticSoundData {
            sample_rate: RATE,
            frames: frames.collect(),
            settings: Default::default(),
            slice: None,
        }))
    }

    /// When the clicks are, in milliseconds.
    fn clicks(song: &Song) -> Vec<f64> {
        let sound = song.0.as_ref().unwrap();
        let ms = 1000.0 / f64::from(sound.sample_rate);
        let mut clicks: Vec<f64> = Vec::new();
        for (i, frame) in sound.frames.iter().enumerate() {
            let now = i as f64 * ms;
            if frame.left.abs() > 0.45 && clicks.last().is_none_or(|last| now - last > 100.0) {
                clicks.push(now);
            }
        }
        clicks
    }

    /// How many times a second it goes from negative to positive.
    fn frequency(song: &Song) -> f64 {
        let sound = song.0.as_ref().unwrap();
        // From between two clicks near the middle.
        let clicks = clicks(song);
        let [from, to] = [clicks[3] + 60.0, clicks[4] - 60.0]
            .map(|ms| (ms / 1000.0 * f64::from(sound.sample_rate)) as usize);
        let pairs = sound.frames[from..to].windows(2);
        let count = pairs.filter(|p| p[0].left < 0.0 && p[1].left >= 0.0);
        count.count() as f64 / ((to - from) as f64 / f64::from(sound.sample_rate))
    }

    #[test]
    fn speed_and_pitch_are_separate() {
        for (speed, pitch) in [(0.75, 1.0), (1.45, 1.0), (1.25, 1.25), (1.0, 1.2)] {
            let changes = Changes {
                speed,
                pitch,
                ..Changes::default()
            };
            let song = song().changed(&changes);
            assert!((song.duration_ms() - 6000.0 / f64::from(speed)).abs() < 0.1);
            let clicks = clicks(&song);
            assert_eq!(clicks.len(), 11, "{changes:?}");
            for (i, time_ms) in clicks.into_iter().enumerate() {
                let expected = (i + 1) as f64 * 500.0 / f64::from(speed);
                assert!((time_ms - expected).abs() < 2.0, "{time_ms} for {expected}");
            }
            let expected = 440.0 * f64::from(pitch);
            let frequency = frequency(&song);
            assert!((frequency - expected).abs() < 6.0, "{frequency} Hz");
        }
    }

    #[test]
    fn part_of_a_song() {
        let changes = Changes {
            start_ms: 1250,
            end_ms: Some(4000),
            ..Changes::default()
        };
        let song = song().changed(&changes);
        assert!((song.duration_ms() - 2750.0).abs() < 0.1);
        let clicks = clicks(&song);
        assert!((clicks[0] - 250.0).abs() < 0.1, "{clicks:?}");
        let frames = &song.0.as_ref().unwrap().frames;
        assert_eq!(frames[0], Frame::ZERO);
        assert_eq!(frames[frames.len() - 1], Frame::ZERO);
    }

    #[test]
    fn stops_when_it_is_not_wanted() {
        let changes = Changes {
            speed: 1.5,
            ..Changes::default()
        };
        let checks = std::cell::Cell::new(0);
        let wanted = || {
            checks.set(checks.get() + 1);
            checks.get() < 3
        };
        assert!(song().changed_while(&changes, wanted).is_none());
        assert_eq!(checks.get(), 3);
    }

    #[test]
    fn loud_peaks_are_rounded_off() {
        assert_eq!(limit(-0.5), -0.5);
        assert!(limit(2.0) <= 1.0 && limit(1.0) > 0.95);
        assert!(limit(-1.2) < limit(-1.1));
    }

    #[test]
    fn volumes() {
        assert_eq!(decibels(1.0), Decibels::IDENTITY);
        assert_eq!(decibels(0.0), Decibels::SILENCE);
        assert!((decibels(0.5).as_amplitude() - 0.5).abs() < 1e-3);
    }

    #[test]
    fn jumps_after_a_stall() {
        let mut clock = Clock::new(1000.0);
        assert_eq!(clock.advance(FRAME_MS, Some(1500.0)), 1500.0);
    }

    #[test]
    fn counts_by_itself_without_audio() {
        let mut clock = Clock::new(-1000.0);
        clock.advance(400.0, None);
        assert_eq!(clock.advance(700.0, None), 100.0);
    }
}
