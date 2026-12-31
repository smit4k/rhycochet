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

/// Something that makes a sound.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cue {
    pub time_ms: f64,
    pub is_hit: bool,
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
    /// How many sides the combo ring has.
    ring_sides: usize,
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
        ring_sides: Ring::FEWEST_SIDES,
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

/// What the combo ring looks like. It gains a side for every so many hits in a
/// row and each miss takes one away, which is based on rhythr's measurements of
/// the game: https://github.com/KillerOp007/rhythr
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ring {
    pub sides: usize,
    /// How much of it is filled, from 0 to 1.
    pub filled: f32,
    /// How far it is turned, in radians.
    pub angle: f32,
}

impl Ring {
    const FEWEST_SIDES: usize = 3;
    const MOST_SIDES: usize = 8;
    const HITS_PER_SIDE: usize = 8;
    const FILL_MS: f64 = 150.0;
    const DRAIN_MS: f64 = 250.0;
    const WOBBLE_MS: f64 = 250.0;

    fn sides(combo: usize) -> usize {
        (Self::FEWEST_SIDES + combo / Self::HITS_PER_SIDE).min(Self::MOST_SIDES)
    }

    /// How much is filled once it has caught up.
    fn filled(combo: usize) -> f32 {
        if Self::sides(combo) == Self::MOST_SIDES {
            return 1.0;
        }
        (combo % Self::HITS_PER_SIDE) as f32 / Self::HITS_PER_SIDE as f32
    }
}

/// How many points a play is worth, from 0 to 1 for the accuracy. `stars` is the
/// map's rating multiplied by the speed. This gives the same points as the
/// scores in the game's database have.
pub fn points(stars: f64, accuracy: f64) -> u64 {
    if stars <= 0.0 || accuracy <= 0.0 {
        return 0;
    }
    // Harder maps lose less for each miss.
    let steepness = (100.0 - 12.0 * stars).max(5.0);
    let skill = stars * 50.0 * (steepness * (accuracy - 1.0)).exp2();
    (skill * skill / 1000.0).round() as u64 * 2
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

    /// When the longest combo of all was lost, which is never if it lasted until
    /// the end. It is the first one if there are several.
    pub fn longest_combo_lost_ms(&self) -> Option<f64> {
        let combos = || {
            let after = self.tallies.iter().map(|(_, tally)| tally.combo);
            std::iter::once(Tally::START.combo).chain(after)
        };
        let longest = combos().max()?;
        let reached = combos().position(|combo| combo == longest)?;
        // There is one more combo than there are tallies, so this is the next.
        self.tallies.get(reached).map(|(time_ms, _)| *time_ms)
    }

    /// What there is to hear. Misses only make a sound if there was at least
    /// this much of a combo to lose. Several at the same moment sound like one.
    pub fn cues(&self, miss_combo: usize) -> Vec<Cue> {
        let mut previous = Tally::START;
        let mut cues: Vec<Cue> = Vec::new();
        for &(time_ms, tally) in &self.tallies {
            let is_hit = tally.hits > previous.hits;
            let is_heard = is_hit || previous.combo >= miss_combo;
            let cue = Cue { time_ms, is_hit };
            if is_heard && cues.last() != Some(&cue) {
                cues.push(cue);
            }
            previous = tally;
        }
        cues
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
                tally.ring_sides = tally.ring_sides.max(Ring::sides(tally.combo));
                tally.health = (tally.health + HEALTH_GAINED).min(1.0);
            } else {
                tally.misses += 1;
                tally.combo = 0;
                tally.ring_sides = (tally.ring_sides - 1).max(Ring::FEWEST_SIDES);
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

    pub fn ring(&self, time_ms: f64) -> Ring {
        let count = self.tallies.partition_point(|(then, _)| *then <= time_ms);
        let tallies = &self.tallies[..count];
        let Some(&(last_ms, last)) = tallies.last() else {
            return Ring {
                sides: Ring::FEWEST_SIDES,
                filled: 0.0,
                angle: 0.0,
            };
        };
        let mut ring = Ring {
            sides: last.ring_sides,
            filled: Ring::filled(last.combo),
            angle: 0.0,
        };
        if last.combo == 0 {
            // It keeps draining if there are more misses.
            let last_hit = tallies.iter().rposition(|(_, tally)| tally.combo > 0);
            if let Some(i) = last_hit {
                let left = 1.0 - (time_ms - tallies[i + 1].0) / Ring::DRAIN_MS;
                ring.filled = Ring::filled(tallies[i].1.combo) * left.max(0.0) as f32;
            }
            return ring;
        }
        let before = count.checked_sub(2).map_or(Tally::START, |i| tallies[i].1);
        let since_ms = time_ms - last_ms;
        if ring.filled < 1.0 {
            // A new side starts it off empty again.
            let previous = Ring::filled(before.combo).min(ring.filled);
            let caught_up = (since_ms / Ring::FILL_MS).min(1.0) as f32;
            ring.filled = previous + (ring.filled - previous) * caught_up;
        }
        if last.ring_sides > before.ring_sides && last.ring_sides < Ring::MOST_SIDES {
            let done = (since_ms / Ring::WOBBLE_MS).min(1.0) as f32;
            ring.angle = 0.12 * (done * 3.0 * std::f32::consts::PI).sin() * (1.0 - done);
        }
        ring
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
    fn hits_are_heard_and_misses_that_end_a_combo() {
        use Outcome::{Hit, Missed, NotPlayed};
        let results = Results::new(vec![
            Missed(10.0),
            Hit(20.0),
            Hit(20.0),
            NotPlayed,
            Missed(30.0),
            Hit(40.0),
            Missed(50.0),
        ]);
        let cues = results.cues(2);
        let cues: Vec<_> = cues.iter().map(|cue| (cue.time_ms, cue.is_hit)).collect();
        assert_eq!(cues, [(20.0, true), (30.0, false), (40.0, true)]);
    }

    #[test]
    fn the_longest_combo_can_be_lost() {
        let lost_ms = |notes: &str| {
            let outcomes = notes.chars().enumerate().map(|(i, note)| match note {
                'h' => Outcome::Hit(i as f64),
                _ => Outcome::Missed(i as f64),
            });
            Results::new(outcomes.collect()).longest_combo_lost_ms()
        };
        assert_eq!(lost_ms("hmhhhmhh"), Some(5.0));
        assert_eq!(lost_ms("hhmhhm"), Some(2.0));
        assert_eq!(lost_ms("hhmhhh"), None);
        assert_eq!(lost_ms("hhh"), None);
        assert_eq!(lost_ms("mm"), Some(0.0));
        assert_eq!(lost_ms(""), None);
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
    fn points_are_the_same_as_in_the_game() {
        assert_eq!(points(1.2661 * 1.45, 1.000000), 16);
        assert_eq!(points(3.1503 * 1.00, 1.000000), 50);
        assert_eq!(points(3.4806 * 1.25, 0.937500), 2);
        assert_eq!(points(8.9344 * 1.00, 0.722222), 58);
        assert_eq!((points(0.0, 1.0), points(3.0, 0.0)), (0, 0));
    }

    #[test]
    fn the_ring_fills_gains_sides_and_drains() {
        let hits = (1..=17).map(|i| Outcome::Hit(f64::from(i) * 1000.0));
        let misses = [Outcome::Missed(18000.0), Outcome::Missed(18100.0)];
        let results = Results::new(hits.chain(misses).collect());
        let ring = |time_ms| {
            let ring = results.ring(time_ms);
            (ring.sides, ring.filled)
        };
        assert_eq!(ring(0.0), (3, 0.0));
        assert_eq!(ring(1075.0), (3, 0.0625));
        assert_eq!(ring(7900.0), (3, 0.875));
        assert_eq!(ring(8000.0), (4, 0.0));
        assert_eq!(ring(17900.0), (5, 0.125));
        assert_eq!(ring(18000.0), (4, 0.125));
        assert_eq!(ring(18125.0), (3, 0.0625));
        assert_eq!(ring(19000.0), (3, 0.0));
        assert!(results.ring(8050.0).angle != 0.0 && results.ring(8300.0).angle == 0.0);
        let long = Results::new((0..40).map(|i| Outcome::Hit(f64::from(i))).collect());
        assert_eq!((long.ring(39.0).sides, long.ring(39.0).filled), (8, 1.0));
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
