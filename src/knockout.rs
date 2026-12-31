//! Several players on the same map, who drop out until one is left.

use clap::ValueEnum;

use crate::changes::Mods;
use crate::judge::{Outcome, Results, Tally};

/// The most players there can be.
pub const MAX_PLAYERS: usize = 32;

/// When players are out, other than when they fail.
#[derive(Clone, Copy, Debug, Default, PartialEq, ValueEnum)]
pub enum Rule {
    /// After missing a note, unless everybody else who is left did too
    #[default]
    Miss,
    /// Never, so that everyone stays in
    Never,
}

pub struct Player {
    pub name: String,
    /// What they played it with.
    pub mods: Mods,
    pub speed: f32,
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
}

/// Decides when everyone is out.
pub fn knock_out(players: &mut [Player], rule: Rule) {
    let notes = players
        .iter()
        .map(|player| player.results.outcomes().len())
        .max();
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
        let missed = |players: &[Player], i: usize| match outcome(&players[i]) {
            Some(Outcome::Missed(time_ms)) => Some(time_ms),
            _ => None,
        };
        // Someone has to win.
        if left.iter().any(|&i| missed(players, i).is_none()) {
            left.retain(|&i| {
                players[i].out_ms = missed(players, i);
                players[i].out_ms.is_none()
            });
        }
    }
    for i in left {
        players[i].out_ms = players[i].failed_ms;
    }
}

/// Who is doing best, as indices. Those who are out come after those who
/// aren't, with the last to go out first.
pub fn standings(players: &[Player], time_ms: f64) -> Vec<usize> {
    // Players hit notes at slightly different times. Until everyone has had the
    // same ones, comparing scores would make them swap places all the time.
    let left = players.iter().filter(|player| !player.is_out(time_ms));
    let count = left.map(|player| player.tally(time_ms).judged()).min();
    let count = count.unwrap_or(usize::MAX);
    let mut order: Vec<_> = (0..players.len()).collect();
    order.sort_by(|&a, &b| {
        let out_ms = |i: usize| {
            let player: &Player = &players[i];
            let out_ms = player.out_ms.filter(|_| player.is_out(time_ms));
            out_ms.unwrap_or(f64::INFINITY)
        };
        let score = |i: usize| players[i].results.after(count).score;
        let by_score = || score(b).cmp(&score(a));
        out_ms(b).total_cmp(&out_ms(a)).then_with(by_score)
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
    fn players_are_out_when_they_miss() {
        let players = players(&["hmhh", "hhhm", "hhhh"], Rule::Miss);
        assert_eq!(outs(&players), [Some(155.0), Some(355.0), None]);
        assert_eq!(standings(&players, 154.0), [0, 1, 2]);
        assert_eq!(standings(&players, 155.0), [1, 2, 0]);
        assert_eq!(standings(&players, 355.0), [2, 1, 0]);

        // Nothing that happens afterwards counts.
        assert_eq!(players[0].tally(1000.0).judged(), 2);
        assert_eq!(players[2].tally(1000.0).judged(), 4);
    }

    #[test]
    fn someone_always_wins() {
        assert_eq!(outs(&players(&["hmmh"], Rule::Miss)), [None]);
        let same = players(&["hmhh", "hmhm", "mhhh"], Rule::Miss);
        assert_eq!(outs(&same), [None, Some(355.0), Some(55.0)]);
        // The last one can miss as much as they want.
        let last = players(&["hmmm", "mhhh"], Rule::Miss);
        assert_eq!(outs(&last), [None, Some(55.0)]);
    }

    #[test]
    fn failing_is_always_out() {
        for rule in [Rule::Miss, Rule::Never] {
            let players = players(&["hh--", "hhh-", "hhhh"], rule);
            assert_eq!(outs(&players), [Some(160.0), Some(260.0), None]);
        }
        let alone = players(&["hmh-", "mmhh"], Rule::Never);
        assert_eq!(outs(&alone), [Some(260.0), None]);
        assert_eq!(standings(&alone, 200.0), [0, 1]);
        assert_eq!(standings(&alone, 300.0), [1, 0]);
    }
}
