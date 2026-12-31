//! Several players on the same map, who drop out until one is left.

use std::cmp::Ordering;
use std::sync::Arc;

use clap::ValueEnum;

use crate::changes::Mods;
use crate::judge::{Outcome, Results, Tally, points};

/// The most players there can be.
pub const MAX_PLAYERS: usize = 32;

/// When players are out, other than when they fail.
#[derive(Clone, Copy, Debug, Default, PartialEq, ValueEnum)]
pub enum Rule {
    /// After losing the longest combo of their whole play, unless everybody else
    /// who is left did too
    #[default]
    MaxCombo,
    /// Never, so that everyone stays in
    Never,
}

/// What decides who is doing best.
#[derive(Clone, Copy, Debug, Default, PartialEq, ValueEnum)]
pub enum Ranking {
    /// How many points the play is worth, which depends on the speed too
    #[default]
    Rp,
    /// How many of the notes were hit
    Accuracy,
    /// The score, which is mostly about long combos
    Score,
}

pub struct Player {
    pub name: String,
    /// What they played it with.
    pub mods: Mods,
    pub speed: f32,
    /// The map's rating at its normal speed for only the part up to each note,
    /// starting with none of them.
    pub ratings: Arc<[f64]>,
    /// How many notes there were before the first in the results.
    pub skipped: usize,
    pub results: Results,
    /// When their replay ends because they failed.
    pub failed_ms: Option<f64>,
    /// When they got knocked out, once that is decided.
    pub out_ms: Option<f64>,
}

impl Player {
    pub fn is_out(&self, time_ms: f64) -> bool {
        self.out_ms.is_some_and(|out_ms| out_ms <= time_ms)
    }

    fn has_failed(&self, time_ms: f64) -> bool {
        self.failed_ms.is_some_and(|failed_ms| failed_ms <= time_ms)
    }

    /// How they are doing. They still play on after they are out.
    pub fn tally(&self, time_ms: f64) -> Tally {
        self.results.at(time_ms)
    }

    /// How many points it is worth so far, as if the map ended there. After the
    /// last note this is what the game gives them.
    pub fn points(&self, tally: &Tally) -> u64 {
        let outcomes = self.results.outcomes().iter();
        let before = outcomes.take_while(|&&outcome| outcome == Outcome::NotPlayed);
        let notes = match tally.judged() {
            0 => 0,
            judged => self.skipped + before.count() + judged,
        };
        let rating = self.ratings.get(notes).or(self.ratings.last());
        let stars = rating.copied().unwrap_or(0.0) * f64::from(self.speed);
        points(stars, tally.accuracy().unwrap_or(1.0))
    }
}

/// Decides when everyone is out.
pub fn knock_out(players: &mut [Player], rule: Rule) {
    let notes = players
        .iter()
        .map(|player| player.results.outcomes().len())
        .max();
    // Which note they lose their longest combo on, and when.
    let losses: Vec<_> = players
        .iter()
        .map(|player| {
            let lost_ms = player.results.longest_combo_lost_ms()?;
            let mut outcomes = player.results.outcomes().iter();
            let note = outcomes.position(|&outcome| outcome == Outcome::Missed(lost_ms))?;
            Some((note, lost_ms))
        })
        .collect();
    let mut left: Vec<_> = (0..players.len()).collect();
    for note in 0..notes.unwrap_or(0) {
        let outcome = |player: &Player| player.results.outcomes().get(note).copied();
        left.retain(|&i| {
            let player = &mut players[i];
            if outcome(player) == Some(Outcome::NotPlayed) {
                player.out_ms = player.failed_ms;
            }
            player.out_ms.is_none()
        });
        if rule == Rule::Never {
            continue;
        }
        let is_lost = |i: usize| losses[i].is_some_and(|(lost, _)| lost == note);
        // Someone has to win.
        if left.iter().any(|&i| !is_lost(i)) {
            left.retain(|&i| {
                if is_lost(i) {
                    players[i].out_ms = losses[i].map(|(_, time_ms)| time_ms);
                }
                !is_lost(i)
            });
        }
    }
    for i in left {
        players[i].out_ms = players[i].failed_ms;
    }
}

/// Who is doing best, as indices. Being out doesn't change that, so that it ends
/// up like the game's own leaderboards. Those who failed aren't on those, so they
/// come after everyone else, with the last to fail first.
pub fn standings(players: &[Player], ranking: Ranking, time_ms: f64) -> Vec<usize> {
    // Players hit notes at slightly different times. Until everyone has had the
    // same ones, comparing them would make them swap places all the time.
    let playing = players.iter().filter_map(|player| {
        let judged = player.tally(time_ms).judged();
        let is_done =
            player.has_failed(time_ms) || judged == player.results.after(usize::MAX).judged();
        (!is_done).then_some(judged)
    });
    let count = playing.min();
    let count = count.unwrap_or(usize::MAX);
    let worth: Vec<_> = players
        .iter()
        .map(|player| {
            let tally = player.results.after(count);
            let points = player.points(&tally) as f64;
            let accuracy = tally.accuracy().unwrap_or(1.0);
            let score = tally.score as f64;
            let first = match ranking {
                Ranking::Rp => points,
                Ranking::Accuracy => accuracy,
                Ranking::Score => score,
            };
            // The others are for when that is the same.
            [first, points, accuracy, score]
        })
        .collect();
    let mut order: Vec<_> = (0..players.len()).collect();
    order.sort_by(|&a, &b| {
        let failed_ms = |i: usize| {
            let player: &Player = &players[i];
            let failed_ms = player.failed_ms.filter(|_| player.has_failed(time_ms));
            failed_ms.unwrap_or(f64::INFINITY)
        };
        let pairs = worth[b].iter().zip(&worth[a]);
        let mut by_worth = pairs.map(|(b, a)| b.total_cmp(a));
        let by_worth = || {
            by_worth
                .find(|order| order.is_ne())
                .unwrap_or(Ordering::Equal)
        };
        let by_failing = failed_ms(b).total_cmp(&failed_ms(a));
        by_failing.then_with(by_worth)
    });
    order
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `h` is a hit, `m` is a miss, and `-` is after failing. There is a note
    /// every 100 ms.
    fn players(all: &[&str], rule: Rule) -> Vec<Player> {
        let players = all.iter().map(|notes| {
            let outcomes = notes.chars().enumerate().map(|(i, note)| {
                let time_ms = i as f64 * 100.0;
                match note {
                    'h' => Outcome::Hit(time_ms),
                    'm' => Outcome::Missed(time_ms + 55.0),
                    _ => Outcome::NotPlayed,
                }
            });
            Player {
                name: String::new(),
                mods: Mods::default(),
                speed: 1.0,
                ratings: vec![5.0; notes.len() + 1].into(),
                skipped: 0,
                results: Results::new(outcomes.collect()),
                failed_ms: notes.find('-').map(|i| i as f64 * 100.0 - 40.0),
                out_ms: None,
            }
        });
        let mut players: Vec<_> = players.collect();
        knock_out(&mut players, rule);
        players
    }

    fn outs(players: &[Player]) -> Vec<Option<f64>> {
        players.iter().map(|player| player.out_ms).collect()
    }

    #[test]
    fn players_who_are_out_are_still_ranked() {
        let players = players(&["hmmh", "hhhm", "hmhh"], Rule::MaxCombo);
        assert_eq!(outs(&players), [Some(155.0), Some(355.0), None]);
        // The first two haven't had as many of the notes yet.
        assert_eq!(standings(&players, Ranking::Rp, 154.0), [0, 1, 2]);
        assert_eq!(standings(&players, Ranking::Rp, 355.0), [1, 2, 0]);
        assert!(players[1].is_out(355.0) && !players[2].is_out(355.0));
        assert_eq!(players[0].tally(1000.0).judged(), 4);
    }

    #[test]
    fn points_build_up_with_the_map() {
        let mut player = players(&["-hhmh"], Rule::Never).remove(0);
        player.ratings = Arc::new([0.0, 1.0, 1.0, 2.0, 3.0, 4.0, 5.0]);
        player.skipped = 1;
        let points = |time_ms| player.points(&player.tally(time_ms));
        assert_eq!(points(0.0), 0);
        assert_eq!(points(100.0), super::points(2.0, 1.0));
        assert_eq!(points(200.0), super::points(3.0, 1.0));
        assert_eq!(points(1000.0), super::points(5.0, 0.75));
    }

    #[test]
    fn players_are_out_when_they_lose_their_longest_combo() {
        // Missing before or after that doesn't matter.
        let all = ["hmhhmh", "hhmhmh", "mhmhhh", "hhhhhh"];
        let players = players(&all, Rule::MaxCombo);
        assert_eq!(outs(&players), [Some(455.0), Some(255.0), None, None]);
    }

    #[test]
    fn someone_wins_even_if_everybody_loses_their_longest_combo() {
        let outs = |all: &[&str]| outs(&players(all, Rule::MaxCombo));
        assert_eq!(outs(&["hhmh", "hmhm"]), [None, Some(155.0)]);
        assert_eq!(outs(&["hhmh", "hhmm"]), [None, None]);
        assert_eq!(outs(&["mmmm", "hmmm"]), [Some(55.0), None]);
    }

    #[test]
    fn players_are_ranked_by_what_is_chosen() {
        use Ranking::{Accuracy, Rp, Score};
        // The first has the longest combo, and the last is the fastest.
        let mut players = players(&["mmhhhhhh", "hhhmhhhh", "hmhhmhmh"], Rule::Never);
        let order = |players: &[Player], ranking| standings(players, ranking, 1000.0);
        players[0].speed = 0.6;
        players[2].speed = 2.0;
        assert_eq!(order(&players, Rp), [2, 1, 0]);
        assert_eq!(order(&players, Accuracy), [1, 0, 2]);
        assert_eq!(order(&players, Score), [0, 1, 2]);

        // Without a rating nobody gets any points.
        for player in &mut players {
            player.ratings = Arc::new([]);
        }
        assert_eq!(order(&players, Rp), [1, 0, 2]);
    }

    #[test]
    fn score_decides_between_the_same_points() {
        let players = players(&["hhmh", "mhhh"], Rule::Never);
        for ranking in Ranking::value_variants() {
            assert_eq!(standings(&players, *ranking, 1000.0), [1, 0]);
        }
    }

    #[test]
    fn failing_is_always_out() {
        for &rule in Rule::value_variants() {
            let players = players(&["hh--", "hhh-", "hhhh"], rule);
            assert_eq!(outs(&players), [Some(160.0), Some(260.0), None]);
        }
        let alone = players(&["hmh-", "mmhh"], Rule::Never);
        assert_eq!(outs(&alone), [Some(260.0), None]);
        assert_eq!(standings(&alone, Ranking::Rp, 200.0), [0, 1]);
        assert_eq!(standings(&alone, Ranking::Rp, 300.0), [1, 0]);
    }
}
