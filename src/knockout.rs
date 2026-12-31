//! Several players on the same map, who drop out until one is left.

use std::cmp::Ordering;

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
    /// The map's rating at that speed, or 0 if it isn't known.
    pub stars: f64,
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

    /// How they are doing, which stays the same after they are out.
    pub fn tally(&self, time_ms: f64) -> Tally {
        self.results
            .at(self.out_ms.map_or(time_ms, |out_ms| out_ms.min(time_ms)))
    }

    /// What the play is worth if it goes on like this.
    pub fn points(&self, tally: &Tally) -> u64 {
        points(self.stars, tally.accuracy().unwrap_or(1.0))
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

/// Who is doing best, as indices. Those who are out come after those who
/// aren't, with the last to go out first.
pub fn standings(players: &[Player], ranking: Ranking, time_ms: f64) -> Vec<usize> {
    // Players hit notes at slightly different times. Until everyone has had the
    // same ones, comparing them would make them swap places all the time.
    let left = players.iter().filter(|player| !player.is_out(time_ms));
    let count = left.map(|player| player.tally(time_ms).judged()).min();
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
        let out_ms = |i: usize| {
            let player: &Player = &players[i];
            let out_ms = player.out_ms.filter(|_| player.is_out(time_ms));
            out_ms.unwrap_or(f64::INFINITY)
        };
        let pairs = worth[b].iter().zip(&worth[a]);
        let mut by_worth = pairs.map(|(b, a)| b.total_cmp(a));
        let by_worth = || {
            by_worth
                .find(|order| order.is_ne())
                .unwrap_or(Ordering::Equal)
        };
        out_ms(b).total_cmp(&out_ms(a)).then_with(by_worth)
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
                stars: 5.0,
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
    fn players_who_are_out_come_last() {
        let players = players(&["hmmh", "hhhm", "hhhh"], Rule::MaxCombo);
        assert_eq!(outs(&players), [Some(155.0), Some(355.0), None]);
        assert_eq!(standings(&players, Ranking::Rp, 154.0), [0, 1, 2]);
        assert_eq!(standings(&players, Ranking::Rp, 155.0), [1, 2, 0]);
        assert_eq!(standings(&players, Ranking::Rp, 355.0), [2, 1, 0]);

        // Nothing that happens afterwards counts.
        assert_eq!(players[0].tally(1000.0).judged(), 2);
        assert_eq!(players[2].tally(1000.0).judged(), 4);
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
        players[0].stars = 3.0;
        players[2].stars = 12.0;
        assert_eq!(order(&players, Rp), [2, 1, 0]);
        assert_eq!(order(&players, Accuracy), [1, 0, 2]);
        assert_eq!(order(&players, Score), [0, 1, 2]);

        // Without a rating nobody gets any points.
        for player in &mut players {
            player.stars = 0.0;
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
