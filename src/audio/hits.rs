//! The sounds that hits and misses make. They are mixed into the song before it
//! is played, so that each is at the exact time that it should be.

use std::sync::Arc;

use anyhow::Result;
use kira::Frame;
use kira::sound::static_sound::StaticSoundData;

use super::{Song, limit};
use crate::judge::Cue;

/// How loud everything is made, as songs leave no room for anything else. Any
/// peaks that are still too loud are rounded off.
const HEADROOM: f32 = 0.6;
/// For maps that don't have a song.
const SAMPLE_RATE: u32 = 44_100;

/// What hits and misses sound like, either of which can be silent.
#[derive(Default)]
pub struct Sounds {
    pub hit: Option<Sound>,
    pub miss: Option<Sound>,
    /// Compared to the song.
    pub volume: f32,
}

pub struct Sound {
    frames: Arc<[Frame]>,
    sample_rate: u32,
}

impl Sound {
    pub fn decode(bytes: Vec<u8>) -> Result<Self> {
        let sound = StaticSoundData::from_cursor(std::io::Cursor::new(bytes))?;
        Ok(Self {
            frames: sound.frames,
            sample_rate: sound.sample_rate,
        })
    }

    fn at_rate(&self, sample_rate: u32) -> Vec<Frame> {
        if sample_rate == self.sample_rate {
            return self.frames.to_vec();
        }
        let step = f64::from(self.sample_rate) / f64::from(sample_rate);
        let length = (self.frames.len() as f64 / step).ceil() as usize;
        let frame = |i: usize, offset: usize| {
            let i = (i + offset).checked_sub(1);
            let frame = i.and_then(|i| self.frames.get(i));
            frame.copied().unwrap_or(Frame::ZERO)
        };
        let frames = (0..length).map(|i| {
            let position = i as f64 * step;
            let (before, t) = (position as usize, position.fract() as f32);
            let [a, b, c, d] = [0, 1, 2, 3].map(|offset| frame(before, offset));
            // A curve through the nearest four.
            b + (c - a + (a * 2.0 - b * 5.0 + c * 4.0 - d + (b * 3.0 - a - c * 3.0 + d) * t) * t)
                * (t * 0.5)
        });
        frames.collect()
    }
}

impl Song {
    /// Adds the sounds of hits and misses, whose times are from the start of the
    /// song as it is now. `volume` is on top of that of the sounds.
    pub fn with_hits(&self, cues: &[Cue], sounds: &Sounds, volume: f32) -> Self {
        let rate = self.0.as_ref().map_or(SAMPLE_RATE, |song| song.sample_rate);
        let volume = volume * sounds.volume;
        let prepare = |sound: &Option<Sound>| {
            let mut frames = sound
                .as_ref()
                .map_or(Vec::new(), |sound| sound.at_rate(rate));
            frames.iter_mut().for_each(|frame| *frame *= volume);
            frames
        };
        let (hit, miss) = (prepare(&sounds.hit), prepare(&sounds.miss));
        let placed = cues.iter().map(|cue| {
            let start = (cue.time_ms.max(0.0) / 1000.0 * f64::from(rate)).round() as usize;
            (start, if cue.is_hit { &hit } else { &miss })
        });
        let end = placed.clone().map(|(start, sound)| start + sound.len());
        let end = end.max().unwrap_or(0);
        if self.0.is_none() && hit.is_empty() && miss.is_empty() {
            return self.clone();
        }

        let mut frames = self
            .0
            .as_ref()
            .map_or(Vec::new(), |song| song.frames.to_vec());
        frames.resize(frames.len().max(end), Frame::ZERO);
        for (start, sound) in placed {
            for (frame, &added) in frames[start..].iter_mut().zip(sound) {
                *frame += added;
            }
        }
        for frame in &mut frames {
            let [left, right] = [frame.left, frame.right].map(|side| limit(side * HEADROOM));
            *frame = Frame::new(left, right);
        }
        Self(Some(StaticSoundData {
            sample_rate: rate,
            frames: Arc::from(frames),
            settings: Default::default(),
            slice: None,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn click(sample_rate: u32) -> Sound {
        Sound {
            frames: Arc::from(vec![Frame::from_mono(0.4); sample_rate as usize / 100]),
            sample_rate,
        }
    }

    fn silence(sample_rate: u32) -> Song {
        Song(Some(StaticSoundData {
            sample_rate,
            frames: Arc::from(vec![Frame::ZERO; sample_rate as usize]),
            settings: Default::default(),
            slice: None,
        }))
    }

    /// When each sound starts in milliseconds, and how loud it is.
    fn heard(song: &Song) -> Vec<(f64, f32)> {
        let sound = song.0.as_ref().unwrap();
        let ms = 1000.0 / f64::from(sound.sample_rate);
        let pairs = sound.frames.windows(2).enumerate();
        let starts = pairs.filter(|(_, pair)| pair[0].left < 0.01 && pair[1].left >= 0.01);
        starts
            .map(|(i, _)| ((i + 1) as f64 * ms, sound.frames[i + 100].left))
            .collect()
    }

    #[test]
    fn hits_and_misses_are_heard_when_they_happen() {
        let sounds = Sounds {
            hit: Some(click(24_000)),
            miss: Some(click(44_100)),
            volume: 1.5,
        };
        let cue = |time_ms, is_hit| Cue { time_ms, is_hit };
        let cues = [cue(100.0, true), cue(400.5, false), cue(995.0, true)];
        for (song, silent) in [(silence(48_000), &sounds), (Song(None), &sounds)] {
            let heard = heard(&song.with_hits(&cues, silent, 0.5));
            assert_eq!(heard.len(), 3, "{heard:?}");
            for ((time_ms, volume), cue) in heard.into_iter().zip(&cues) {
                assert!((time_ms - cue.time_ms).abs() < 0.1, "{time_ms} for {cue:?}");
                assert!((volume - 0.4 * 0.75 * HEADROOM).abs() < 1e-3, "{volume}");
            }
        }
        // The last one isn't cut off by the end of the song.
        let song = silence(48_000).with_hits(&cues, &sounds, 1.0);
        assert!((song.duration_ms() - 1005.0).abs() < 0.1);
    }

    #[test]
    fn it_is_never_too_loud() {
        let sounds = Sounds {
            hit: Some(click(48_000)),
            miss: None,
            volume: 4.0,
        };
        let cues = [Cue {
            time_ms: 10.0,
            is_hit: true,
        }; 3];
        let song = silence(48_000).with_hits(&cues, &sounds, 1.0);
        let frames = &song.0.unwrap().frames;
        assert!(frames.iter().all(|frame| frame.left <= 1.0));
    }

    #[test]
    fn a_map_can_have_no_sound_at_all() {
        let cues = [Cue {
            time_ms: 10.0,
            is_hit: true,
        }];
        let song = Song(None).with_hits(&cues, &Sounds::default(), 1.0);
        assert!(song.0.is_none());
    }
}
