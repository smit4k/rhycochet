//! Audio playback, and the clock that keeps the picture in time with it.

use std::fs::File;
use std::io::{BufWriter, Cursor, Write};
use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use kira::sound::PlaybackState;
use kira::sound::static_sound::{StaticSoundData, StaticSoundHandle};
use kira::{AudioManager, AudioManagerSettings, Decibels, Frame};

use crate::settings::Audio;

/// Time between playback starting and the song starting, the same as in
/// the open-source client by default.
pub const LEAD_IN: Duration = Duration::from_millis(1500);

/// How far the position kira reports is ahead of what can be heard. It is that
/// of the samples being handed to the system, which are then buffered for a
/// while. kira doesn't tell us how long, so this was measured
/// by recording the output on Windows with its default buffer size. Wireless
/// headphones add a delay of their own, which this doesn't include.
const OUTPUT_LATENCY_MS: f64 = 28.0;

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
                let mut manager = AudioManager::new(AudioManagerSettings::default())
                    .context("could not open an audio output device")?;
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
        let position_ms = handle.position() * 1000.0;
        (handle.state() == PlaybackState::Playing && position_ms > 0.0)
            .then_some(position_ms - OUTPUT_LATENCY_MS)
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
