//! How everyone in a knockout is doing. It is laid out like danser-go's, with a
//! row for each player that goes from one side of the screen to the other.

use std::f32::consts::FRAC_PI_2;

use glam::{FloatExt, Vec2, Vec3, Vec4};

use super::glow;
use super::stage::{Frame, Image, Plane, Writer};
use crate::changes::{Mod, Mods};
use crate::dance::Options;
use crate::judge::Tally;
use crate::knockout::{Player, Ranking, standings};

/// How long a cursor takes to go away.
const LEAVE_MS: f64 = 400.0;
/// How long the name of someone who is out is where their cursor was.
const NAME_MS: f64 = 1200.0;
/// How long it takes to move to another row.
const MOVE_MS: f64 = 300.0;
/// How long it takes to count to a new score, or number of points.
const COUNT_MS: f64 = 200.0;

/// The radius of cursors with everyone in, and with one player left. These and
/// how it changes are danser-go's.
const CURSOR_SIZES: [f32; 2] = [3.0, 7.0];
const FULL: f32 = 51.0;

/// What the sizes here are compared to.
pub const SCREEN_HEIGHT: f32 = 4.7;
/// The same part of the screen as danser-go's, which has room for 51 rows.
const TEXT_SIZE: f32 = SCREEN_HEIGHT * 0.9 / 51.0;
const ROW_HEIGHT: f32 = TEXT_SIZE * 1.04;
/// This and what follows are compared to the size of the text.
const MODS_SIZE: f32 = 0.8;
/// What text is centred on, above the line that it is on.
const TEXT_MIDDLE: f32 = 0.35;
/// Between the rows and the sides of the screen.
const MARGIN: f32 = 0.5;
/// Where columns are from there.
const GRADE_CENTRE: f32 = 5.2;
const NAME_LEFT: f32 = 6.1;
const COMBO_RIGHT: f32 = 6.2;
/// The RP is after the accuracy, and moves the grade and name by this much.
const RP_WIDTH: f32 = 4.4;
const RP_RIGHT: f32 = 8.5;
/// The grades have some space around them in their images.
const GRADE_SIZE: Vec2 = Vec2::new(1.39, 1.29);
const OUT_OPACITY: f32 = 0.3;

/// These look about as different from each other as they can.
const HUES: [f32; 9] = [0.0, 28.0, 54.0, 110.0, 172.0, 205.0, 242.0, 280.0, 318.0];

/// The colour of a player's cursor, which nobody else has.
pub fn colour(player: usize, players: usize) -> Vec3 {
    let place = player as f32 / players.max(1) as f32 * HUES.len() as f32;
    let before = (place as usize).min(HUES.len() - 1);
    let after = HUES.get(before + 1).copied().unwrap_or(360.0);
    let colour = glow::colour(HUES[before].lerp(after, place.fract()));
    // With this many the ones next to each other would be too similar.
    let is_pale = players > HUES.len() && player % 2 == 1;
    colour.lerp(Vec3::ONE, if is_pale { 0.55 } else { 0.0 })
}

/// How much of a player's cursor there still is, from 0 to 1.
pub fn presence(player: &Player, time_ms: f64) -> f32 {
    let Some(out_ms) = player.out_ms else {
        return 1.0;
    };
    let left = (1.0 - (time_ms - out_ms) / LEAVE_MS).clamp(0.0, 1.0) as f32;
    left * left * (3.0 - 2.0 * left)
}

/// How big cursors are compared to normal, so that they can be told apart.
/// `left` is how many there are.
pub fn cursor_scale(left: f32, players: usize) -> f32 {
    let part = (left / FULL.max(players as f32) * FRAC_PI_2).sin();
    let [smallest, biggest] = CURSOR_SIZES;
    smallest.lerp(biggest, (1.0 - part).powi(3)) / Options::default().size
}

/// Text that can be read on top of anything.
#[expect(clippy::too_many_arguments)]
fn write(
    frame: &mut Frame,
    writer: &mut Writer,
    plane: &Plane,
    text: &str,
    middle: Vec2,
    align: f32,
    size: f32,
    colour: Vec4,
) {
    let position = middle - Vec2::Y * size * TEXT_MIDDLE;
    let shadow = Vec3::ZERO.extend(colour.w * 0.7);
    let below = position + Vec2::new(0.06, -0.06) * size;
    let size = Vec2::splat(size);
    writer.text(frame, plane, text, below, align, size, shadow);
    writer.text(frame, plane, text, position, align, size, colour);
}

/// Shows who was just knocked out, where their cursor was.
pub fn add_out(
    frame: &mut Frame,
    writer: &mut Writer,
    plane: &Plane,
    player: &Player,
    cursor: Vec2,
    colour: Vec3,
    time_ms: f64,
) {
    let Some(out_ms) = player.out_ms.filter(|&out_ms| out_ms <= time_ms) else {
        return;
    };
    let part = ((time_ms - out_ms) / NAME_MS) as f32;
    if part >= 1.0 {
        return;
    }
    let middle = cursor - Vec2::Y * 0.3 * part;
    let colour = bright(colour).extend(1.0 - part * part);
    write(
        frame,
        writer,
        plane,
        &player.name,
        middle,
        0.5,
        TEXT_SIZE,
        colour,
    );
}

/// Dark colours would be hard to read.
fn bright(colour: Vec3) -> Vec3 {
    let brightness = colour.dot(Vec3::new(0.3, 0.59, 0.11));
    colour.lerp(Vec3::ONE, (0.45 - brightness).max(0.0))
}

/// `plane` is one that the screen is on, and `half_width` is how far it goes.
pub fn add_list(
    frame: &mut Frame,
    writer: &mut Writer,
    plane: &Plane,
    half_width: f32,
    players: &[Player],
    ranking: Ranking,
    time_ms: f64,
) {
    let size = TEXT_SIZE;
    let top = ROW_HEIGHT * players.len() as f32 / 2.0;
    let places = places(players, ranking, time_ms);
    let edge = half_width - MARGIN * size;
    for (i, (player, place)) in players.iter().zip(places).enumerate() {
        let own_colour = colour(i, players.len());
        let opacity = OUT_OPACITY.lerp(1.0, presence(player, time_ms));
        let tally = player.tally(time_ms);
        let y = top - (place + 0.5) * ROW_HEIGHT;
        let from_left = |x: f32| Vec2::new(x * size - edge, y);
        let from_right = |x: f32| Vec2::new(edge - x * size, y);
        let white = Vec3::ONE.extend(opacity);

        let accuracy = tally.accuracy().unwrap_or(1.0);
        let accuracy = format!("{:.2}%", (accuracy * 10_000.0).floor() / 100.0);
        let position = from_left(0.0);
        write(frame, writer, plane, &accuracy, position, 0.0, size, white);
        // Maps without a rating have no RP.
        let is_rated = player.ratings.last().is_some_and(|&stars| stars > 0.0);
        let moved = if is_rated { RP_WIDTH } else { 0.0 };
        if is_rated {
            let points = counting(player, time_ms, |tally| player.points(tally));
            let points = format!("{} RP", with_commas(points));
            let position = from_left(RP_RIGHT);
            write(frame, writer, plane, &points, position, 1.0, size, white);
        }
        if let Some(grade) = tally.grade() {
            let (centre, size) = (from_left(moved + GRADE_CENTRE), GRADE_SIZE * size);
            frame.image(Image::Grade(grade), plane, centre, size, white);
        }
        let colour = bright(own_colour).extend(opacity);
        let position = from_left(moved + NAME_LEFT);
        let name = &player.name;
        write(frame, writer, plane, name, position, 0.0, size, colour);
        let mods = describe(player.mods, player.speed);
        if !mods.is_empty() {
            let left = position.x + writer.width(name) * size;
            // They are on the same line as the name.
            let below = (1.0 - MODS_SIZE) * TEXT_MIDDLE;
            let position = Vec2::new(left + 0.1 * size, y - below * size);
            let size = MODS_SIZE * size;
            write(frame, writer, plane, &mods, position, 0.0, size, white);
        }

        let combo = format!("{}x", tally.combo);
        let position = from_right(COMBO_RIGHT);
        write(frame, writer, plane, &combo, position, 1.0, size, white);
        let score = with_commas(counting(player, time_ms, |tally| tally.score));
        let position = from_right(0.0);
        write(frame, writer, plane, &score, position, 1.0, size, white);
    }
}

/// Such as "+HR 1.45x", or nothing for a normal play.
fn describe(mods: Mods, speed: f32) -> String {
    let short = |option| match option {
        Mod::Mirror => "MR",
        Mod::DoubleMirror => "DM",
        Mod::HardRock => "HR",
        Mod::Ghost => "GH",
        Mod::HalfGhost => "HG",
        Mod::Chaos => "CH",
    };
    let mods: String = mods.iter().map(short).collect();
    let speed = (speed != 1.0).then(|| format!("{speed:.2}x"));
    let parts: Vec<_> = Some(mods)
        .filter(|mods| !mods.is_empty())
        .into_iter()
        .chain(speed)
        .collect();
    match parts.is_empty() {
        true => String::new(),
        false => format!("+{}", parts.join(" ")),
    }
}

/// Something like the score, which takes a moment to change.
fn counting(player: &Player, time_ms: f64, number: impl Fn(&Tally) -> u64) -> u64 {
    const SAMPLES: u32 = 12;
    let number = |i: u32| {
        let ago_ms = f64::from(i) / f64::from(SAMPLES) * COUNT_MS;
        number(&player.tally(time_ms - ago_ms))
    };
    let now = number(0);
    // It has to get there even if this isn't exact.
    if number(SAMPLES) == now {
        return now;
    }
    (0..SAMPLES).map(number).sum::<u64>() / u64::from(SAMPLES)
}

pub(super) fn with_commas(number: u64) -> String {
    let digits = number.to_string();
    let mut text = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

/// Which row each player is in, which is in between two while they are moving.
fn places(players: &[Player], ranking: Ranking, time_ms: f64) -> Vec<f32> {
    const SAMPLES: usize = 16;
    let mut places = vec![0.0; players.len()];
    let mut total = 0.0;
    for sample in 0..SAMPLES {
        let part = (sample as f32 + 0.5) / SAMPLES as f32;
        // It starts and ends slowly.
        let weight = part * (1.0 - part);
        total += weight;
        let then_ms = time_ms - f64::from(part) * MOVE_MS;
        let order = standings(players, ranking, then_ms);
        for (place, player) in order.into_iter().enumerate() {
            places[player] += place as f32 * weight;
        }
    }
    places.iter().map(|place| place / total).collect()
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::judge::{Outcome, Results};
    use crate::knockout::{Rule, knock_out};

    fn player(outcome: Outcome) -> Player {
        Player {
            name: String::new(),
            mods: Mods::default(),
            speed: 1.0,
            ratings: Arc::new([0.0, 5.0]),
            skipped: 0,
            results: Results::new(vec![outcome]),
            failed_ms: None,
            out_ms: None,
        }
    }

    #[test]
    fn players_move_smoothly_and_leave() {
        let mut players = [player(Outcome::Missed(1000.0)), player(Outcome::Hit(950.0))];
        knock_out(&mut players, Rule::MaxCombo);
        assert_eq!(places(&players, Ranking::Rp, 999.0), [0.0, 1.0]);
        let middle = places(&players, Ranking::Rp, 1150.0);
        assert!((middle[0] - 0.5).abs() < 0.05 && (middle[1] - 0.5).abs() < 0.05);
        let done = places(&players, Ranking::Rp, 1300.0);
        assert!((done[0] - 1.0).abs() < 1e-5 && done[1].abs() < 1e-5);

        let at = |time_ms| presence(&players[0], time_ms);
        assert_eq!((at(1000.0), at(1200.0), at(1400.0)), (1.0, 0.5, 0.0));
        assert_eq!(presence(&players[1], 1e6), 1.0);
    }

    #[test]
    fn every_player_has_their_own_colour() {
        for count in 1..=crate::knockout::MAX_PLAYERS {
            let colours: Vec<_> = (0..count).map(|i| colour(i, count)).collect();
            for (i, a) in colours.iter().enumerate() {
                for b in &colours[..i] {
                    assert!(a.distance(*b) > 0.08, "{count}: {a} {b}");
                }
            }
        }
    }

    #[test]
    fn cursors_get_bigger_as_players_leave() {
        let size = |left| cursor_scale(left, 60) * Options::default().size;
        assert_eq!(size(60.0), 3.0);
        assert!(size(30.0) > 3.0 && size(30.0) < size(7.0) && size(7.0) < size(1.0));
        assert_eq!(size(0.0), 7.0);
    }

    #[test]
    fn scores_count_up() {
        let player = player(Outcome::Hit(1000.0));
        let counting_score = |time_ms| counting(&player, time_ms, |tally| tally.score);
        assert_eq!(counting_score(999.0), 0);
        assert!((1..100).contains(&counting_score(1100.0)));
        assert_eq!(counting_score(1200.0), 100);
        let texts = [0, 999, 1000, 26_245_000].map(with_commas);
        assert_eq!(texts, ["0", "999", "1,000", "26,245,000"]);
    }

    #[test]
    fn mods_are_short() {
        assert_eq!(describe(Mods::default(), 1.0), "");
        assert_eq!(describe(Mods::default(), 1.45), "+1.45x");
        let mods = [Mod::HardRock, Mod::Ghost].into_iter().collect();
        assert_eq!(describe(mods, 1.0), "+HRGH");
        assert_eq!(describe(mods, 0.8), "+HRGH 0.80x");
    }
}
