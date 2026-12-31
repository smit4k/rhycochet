//! Which notes get hit. Everything here was worked out from scores in the
//! game's database, where it gives the same results as the game did.

use std::ops::Range;

use glam::Vec2;

use crate::dance::Mover;
use crate::map::Note;

/// How far the cursor can be from the middle of a note on each axis.
const REACH: f32 = 0.57;
/// How long after its time a note can still be hit, however fast the map is.
const WINDOW_MS: u32 = 55;
/// Of the most there can be.
const HEALTH_LOST: f32 = 0.25;
const HEALTH_GAINED: f32 = 0.125;
/// For each hit, multiplied by the combo.
const SCORE: u64 = 100;

/// Positions are rounded in replays.
const ROUNDING: f32 = 1e-3;

/// What happened to a note, and when.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Outcome {
    Hit(f64),
    Missed(f64),
    /// The replay starts after it or was over before then.
    NotPlayed,
}

/// Everything that has happened up to some moment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tally {
    pub hits: usize,
    pub misses: usize,
    /// How many hits there have been since the last miss.
    pub combo: usize,
    pub score: u64,
    /// From 0 to 1.
    pub health: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Grade {
    SS,
    S,
    A,
    B,
    C,
    D,
    F,
}

impl Grade {
    pub const ALL: [Self; 7] = [
        Self::SS,
        Self::S,
        Self::A,
        Self::B,
        Self::C,
        Self::D,
        Self::F,
    ];
}

impl Tally {
    const START: Self = Self {
        hits: 0,
        misses: 0,
        combo: 0,
        score: 0,
        health: 1.0,
    };

    pub fn judged(&self) -> usize {
        self.hits + self.misses
    }

    /// From 0 to 1, or `None` before the first note.
    pub fn accuracy(&self) -> Option<f64> {
        (self.judged() > 0).then(|| self.hits as f64 / self.judged() as f64)
    }

    /// These limits are from Sound Space Plus, the old version of the game:
    /// https://github.com/Rhythia/sound-space-plus
    pub fn grade(&self) -> Option<Grade> {
        self.accuracy().map(|accuracy| match accuracy {
            1.0.. => Grade::SS,
            0.98.. => Grade::S,
            0.95.. => Grade::A,
            0.90.. => Grade::B,
            0.85.. => Grade::C,
            0.80.. => Grade::D,
            _ => Grade::F,
        })
    }
}

pub struct Results {
    /// For each of the notes.
    outcomes: Vec<Outcome>,
    /// After each hit and miss, in order.
    tallies: Vec<(f64, Tally)>,
}

impl Results {
    /// Replays only have whole milliseconds.
    pub const ROUNDING_MS: f64 = 2.0;
    /// How long after its time a note can still be there.
    pub const LONGEST_LEFT_MS: f64 = WINDOW_MS as f64 + Self::ROUNDING_MS;

    /// For cursors that share the notes.
    pub fn of_dance(notes: &[Note], cursors: &[&dyn Mover]) -> Self {
        let outcomes = notes.iter().map(|note| {
            let mut times = (0..=WINDOW_MS).map(|late| f64::from(note.time_ms + late));
            let hit = times.find(|&time_ms| {
                let mut positions = cursors.iter().map(|cursor| cursor.position(time_ms));
                positions.any(|position| touches(note, position))
            });
            hit.map_or(Outcome::Missed(missed_ms(note)), Outcome::Hit)
        });
        Self::new(outcomes.collect())
    }

    /// `hits` are when each hit was and where the cursor was then. Only the
    /// `judged` notes were reached between the start and end. Also returns how many
    /// of the hits weren't on any note, which is none if this is the same map.
    pub fn of_replay(notes: &[Note], hits: &[(f64, Vec2)], judged: Range<usize>) -> (Self, usize) {
        let mut outcomes: Vec<_> = notes
            .iter()
            .enumerate()
            .map(|(i, note)| match judged.contains(&i) {
                true => Outcome::Missed(missed_ms(note)),
                false => Outcome::NotPlayed,
            })
            .collect();
        let mut unmatched = 0;
        for &(time_ms, position) in hits {
            let earliest_ms = time_ms - Self::LONGEST_LEFT_MS;
            let first = notes.partition_point(|n| f64::from(n.time_ms) < earliest_ms);
            let last =
                notes.partition_point(|n| f64::from(n.time_ms) <= time_ms + Self::ROUNDING_MS);
            let mut possible = (first..last.min(judged.end)).filter(|&i| {
                matches!(outcomes[i], Outcome::Missed(_)) && touches(&notes[i], position)
            });
            match possible.next() {
                Some(i) => outcomes[i] = Outcome::Hit(time_ms),
                // It could be for a note from just before the start.
                None if time_ms <= Self::LONGEST_LEFT_MS => {}
                None => unmatched += 1,
            }
        }
        (Self::new(outcomes), unmatched)
    }

    /// When a note was hit by someone who wasn't out by then, or when the last
    /// of them missed it. `players` are their results and when they are out.
    pub fn of_anyone(players: &[(&Self, f64)]) -> Self {
        let count = players.iter().map(|(player, _)| player.outcomes.len());
        let outcomes = (0..count.max().unwrap_or(0)).map(|note| {
            let outcomes = players.iter().filter_map(|(player, out_ms)| {
                let outcome = *player.outcomes.get(note)?;
                let is_in = |time_ms: &f64| time_ms <= out_ms;
                match &outcome {
                    Outcome::Hit(time_ms) | Outcome::Missed(time_ms) => {
                        is_in(time_ms).then_some(outcome)
                    }
                    Outcome::NotPlayed => None,
                }
            });
            let best = outcomes.reduce(|a, b| match (a, b) {
                (Outcome::Hit(a), Outcome::Hit(b)) => Outcome::Hit(a.min(b)),
                (Outcome::Missed(a), Outcome::Missed(b)) => Outcome::Missed(a.max(b)),
                (Outcome::Hit(_), _) => a,
                _ => b,
            });
            best.unwrap_or(Outcome::NotPlayed)
        });
        Self::new(outcomes.collect())
    }

    /// The same, but with everything at a different speed.
    pub fn scaled(self, scale: f64) -> Self {
        let outcomes = self.outcomes.into_iter().map(|outcome| match outcome {
            Outcome::Hit(time_ms) => Outcome::Hit(time_ms * scale),
            Outcome::Missed(time_ms) => Outcome::Missed(time_ms * scale),
            Outcome::NotPlayed => Outcome::NotPlayed,
        });
        let tallies = self.tallies.into_iter();
        Self {
            outcomes: outcomes.collect(),
            tallies: tallies.map(|(ms, tally)| (ms * scale, tally)).collect(),
        }
    }

    /// How it was going after this many hits and misses.
    pub fn after(&self, count: usize) -> Tally {
        let last = count.min(self.tallies.len()).checked_sub(1);
        last.map_or(Tally::START, |i| self.tallies[i].1)
    }

    /// When the last hit or miss is.
    pub fn end_ms(&self) -> Option<f64> {
        self.tallies.last().map(|(time_ms, _)| *time_ms)
    }

    pub fn outcomes(&self) -> &[Outcome] {
        &self.outcomes
    }

    pub fn new(outcomes: Vec<Outcome>) -> Self {
        let mut events: Vec<_> = outcomes
            .iter()
            .filter_map(|outcome| match *outcome {
                Outcome::Hit(time_ms) => Some((time_ms, true)),
                Outcome::Missed(time_ms) => Some((time_ms, false)),
                Outcome::NotPlayed => None,
            })
            .collect();
        events.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut tally = Tally::START;
        let tallies = events.into_iter().map(|(time_ms, is_hit)| {
            if is_hit {
                tally.hits += 1;
                tally.combo += 1;
                tally.score += SCORE * tally.combo as u64;
                tally.health = (tally.health + HEALTH_GAINED).min(1.0);
            } else {
                tally.misses += 1;
                tally.combo = 0;
                tally.health = (tally.health - HEALTH_LOST).max(0.0);
            }
            (time_ms, tally)
        });
        Self {
            tallies: tallies.collect(),
            outcomes,
        }
    }

    pub fn at(&self, time_ms: f64) -> Tally {
        let count = self.tallies.partition_point(|(then, _)| *then <= time_ms);
        let last = count.checked_sub(1).map(|i| self.tallies[i].1);
        last.unwrap_or(Tally::START)
    }

    /// Whether a note is still there to be hit, once it has started to appear.
    pub fn is_left(&self, note: usize, time_ms: f64) -> bool {
        match self.outcomes[note] {
            Outcome::Hit(then) | Outcome::Missed(then) => then > time_ms,
            Outcome::NotPlayed => true,
        }
    }
}

fn missed_ms(note: &Note) -> f64 {
    f64::from(note.time_ms + WINDOW_MS)
}

fn touches(note: &Note, cursor: Vec2) -> bool {
    (note.position - cursor).abs().max_element() <= REACH + ROUNDING
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Moving;

    impl Mover for Moving {
        /// Moves right by 1 every 100 ms.
        fn position(&self, time_ms: f64) -> Vec2 {
            Vec2::new(time_ms as f32 / 100.0, 0.0)
        }
    }

    fn note(time_ms: u32, x: f32) -> Note {
        Note {
            time_ms,
            position: Vec2::new(x, 0.0),
        }
    }

    #[test]
    fn notes_can_be_hit_late_but_not_early() {
        let notes = [
            note(100, 1.0),
            note(200, 2.9),
            note(300, 4.2),
            note(400, 3.3),
        ];
        let results = Results::of_dance(&notes, &[&Moving]);
        let expected = [
            Outcome::Hit(100.0),
            Outcome::Hit(233.0),
            Outcome::Missed(355.0),
            Outcome::Missed(455.0),
        ];
        assert_eq!(results.outcomes, expected);
        assert!(results.is_left(1, 232.0) && !results.is_left(1, 233.0));

        let tally = |time_ms| results.at(time_ms);
        assert_eq!(tally(99.0), Tally::START);
        assert_eq!((tally(233.0).hits, tally(233.0).misses), (2, 0));
        assert_eq!((tally(455.0).hits, tally(455.0).misses), (2, 2));
        assert_eq!(tally(455.0).health, 0.5);
        assert_eq!((tally(233.0).combo, tally(233.0).score), (2, 300));
        assert_eq!((tally(455.0).combo, tally(455.0).score), (0, 300));
        assert_eq!(results.after(1), tally(100.0));
        assert_eq!(tally(99.0).grade(), None);
        assert_eq!(tally(233.0).grade(), Some(Grade::SS));
        assert_eq!(tally(455.0).grade(), Some(Grade::F));
    }

    #[test]
    fn replayed_hits_are_matched_to_notes() {
        let notes = [
            note(100, 0.0),
            note(100, 1.0),
            note(150, 1.0),
            note(900, 0.0),
        ];
        let at = |time_ms, x| (time_ms, Vec2::new(x, 0.0));
        let hits = [at(110.0, 1.2), at(160.0, 0.9)];
        let (results, unmatched) = Results::of_replay(&notes, &hits, 0..3);
        let expected = [
            Outcome::Missed(155.0),
            Outcome::Hit(110.0),
            Outcome::Hit(160.0),
            Outcome::NotPlayed,
        ];
        assert_eq!((results.outcomes, unmatched), (expected.to_vec(), 0));
        let (_, unmatched) = Results::of_replay(&notes, &[at(500.0, 0.0)], 0..3);
        assert_eq!(unmatched, 1);
        let (later, _) = Results::of_replay(&notes, &[], 3..4);
        assert_eq!(
            later.outcomes[2..],
            [Outcome::NotPlayed, Outcome::Missed(955.0)]
        );
    }

    #[test]
    fn notes_are_gone_once_anyone_hits_them() {
        use Outcome::*;
        let a = Results::new(vec![Hit(10.0), Missed(155.0), Missed(255.0), NotPlayed]);
        let b = Results::new(vec![Hit(5.0), Hit(120.0), Missed(265.0), Hit(300.0)]);
        let both = Results::of_anyone(&[(&a, f64::INFINITY), (&b, f64::INFINITY)]);
        assert_eq!(
            both.outcomes,
            [Hit(5.0), Hit(120.0), Missed(265.0), Hit(300.0)]
        );
        let without = Results::of_anyone(&[(&a, f64::INFINITY), (&b, 110.0)]);
        assert_eq!(
            without.outcomes,
            [Hit(5.0), Missed(155.0), Missed(255.0), NotPlayed]
        );
        assert_eq!(b.scaled(2.0).at(240.0).hits, 2);
    }
}
