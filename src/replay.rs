//! Replays, which are files (`.rhr`) or the player's own scores. The game keeps
//! those in its database, in the same format.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result, bail, ensure};
use glam::Vec2;
use rusqlite::{Connection, OpenFlags, OptionalExtension};

use crate::changes::{Changes, Mod, Mods};
use crate::dance::Mover;
use crate::game::data_folder;
use crate::judge::Results;
use crate::map::Note;

/// Versions are dates. This is the first to say whether the pitch was locked.
const PITCH_LOCK_VERSION: u32 = 20260803;
const FIRST_VERSION: u32 = 20260517;
const FRAME_LENGTH: usize = 17;

/// A score that can be watched.
#[derive(Clone, Debug, PartialEq)]
pub struct Score {
    pub id: i64,
    /// In the player's time zone, such as "2026-10-23 19:22".
    pub played_at: String,
    /// From 0 to 100.
    pub accuracy: f64,
    pub misses: u32,
    pub speed: f32,
    pub mods: Mods,
    pub passed: bool,
    pub map: ScoreMap,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ScoreMap {
    /// The name that map files have for themselves.
    pub id: String,
    pub title: String,
    /// `None` if it isn't in the game's library any more.
    pub path: Option<PathBuf>,
}

/// Lists scores that have a replay, newest first.
pub fn scores() -> Result<Vec<Score>> {
    scores_in(&open()?)
}

const SCORES: &str = "
    SELECT Scores.Id, strftime('%Y-%m-%d %H:%M', CreatedAt, 'localtime'), Accuracy, Misses,
        Speed, Mods, Passed, LegacyMapId, Title, Path
    FROM Scores LEFT JOIN Maps ON MapHash = BeatmapHash
    WHERE Replay IS NOT NULL GROUP BY Scores.Id ORDER BY CreatedAt DESC, Scores.Id DESC";

fn scores_in(database: &Connection) -> Result<Vec<Score>> {
    let folder = data_folder().unwrap_or_default();
    let mut query = database.prepare(SCORES)?;
    let scores = query.query_map([], |row| {
        let id: Option<String> = row.get(7)?;
        let id = id.unwrap_or_default();
        let title: Option<String> = row.get(8)?;
        let path: Option<String> = row.get(9)?;
        let mods: Option<String> = row.get(5)?;
        Ok(Score {
            id: row.get(0)?,
            played_at: row.get::<_, Option<String>>(1)?.unwrap_or_default(),
            accuracy: row.get(2)?,
            misses: row.get(3)?,
            speed: row.get(4)?,
            mods: read_mods(&mods.unwrap_or_default()),
            passed: row.get(6)?,
            map: ScoreMap {
                title: title.unwrap_or_else(|| id.clone()),
                id,
                path: path.map(|path| in_folder(&folder, &path)),
            },
        })
    })?;
    Ok(scores.collect::<rusqlite::Result<_>>()?)
}

impl Score {
    /// Whether it is for a map, which might not be from the game's library.
    pub fn is_for(&self, path: &Path, id: &str) -> bool {
        match &self.map.path {
            Some(own) if own == path => true,
            // Another file in the library is another version of the map.
            Some(own) if own.parent() == path.parent() => false,
            _ => !id.is_empty() && self.map.id == id,
        }
    }
}

/// The game's paths start with a slash, but are from its data folder.
fn in_folder(folder: &Path, path: &str) -> PathBuf {
    folder.join(path.trim_start_matches(['/', '\\']))
}

/// Whether a file should be a replay, going by its name.
pub fn is_replay(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("rhr"))
}

/// It is never changed, as it belongs to the game.
fn open() -> Result<Connection> {
    let folder = data_folder().context("could not find Rhythia's data folder")?;
    let path = folder.join("rhythia.db");
    ensure!(path.is_file(), "could not find Rhythia's maps and scores");
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    Connection::open_with_flags(path, flags).context("could not open Rhythia's maps and scores")
}

/// How somebody played a map. Times are how far into the map it was, whatever
/// its speed.
#[derive(Clone, Debug, PartialEq)]
pub struct Replay {
    pub player: String,
    /// The name that map files have for themselves.
    pub map_id: String,
    /// For one version of the map.
    map_hash: String,
    /// From 0 to 100.
    pub accuracy: f32,
    pub misses: u32,
    pub mods: Mods,
    pub speed: f32,
    /// Whether the song sounded as high as it normally does.
    pub pitch_lock: bool,
    pub start_ms: u32,
    /// `None` if the player got to the end.
    pub failed_ms: Option<u32>,
    /// How many notes there were until the end, or until the player failed.
    pub judged: usize,
    frames: Vec<Frame>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Frame {
    time_ms: i32,
    position: Vec2,
    /// Whether it is there because a note was hit.
    is_hit: bool,
}

impl Replay {
    /// Loads the replay of a score.
    pub fn load(score: i64) -> Result<Self> {
        let query = "SELECT Replay FROM Scores WHERE Id = ?1";
        let bytes: Option<Option<Vec<u8>>> = open()?
            .query_row(query, [score], |row| row.get(0))
            .optional()?;
        let bytes = bytes.with_context(|| format!("there is no score {score}"))?;
        let bytes = bytes.context("that score doesn't have a replay")?;
        Self::parse(&bytes).context("could not read the replay")
    }

    pub fn read(path: &Path) -> Result<Self> {
        let bytes =
            std::fs::read(path).with_context(|| format!("could not read {}", path.display()))?;
        Self::parse(&bytes).context("could not read the replay")
    }

    /// Finds its map in the game's library.
    pub fn map(&self) -> Result<PathBuf> {
        let path = self.map_in(&open()?, &data_folder().unwrap_or_default())?;
        path.with_context(|| {
            let id = &self.map_id;
            format!("this replay's map isn't in Rhythia's library: {id}")
        })
    }

    /// Another version of the map is better than nothing.
    fn map_in(&self, database: &Connection, folder: &Path) -> Result<Option<PathBuf>> {
        let mut query = database.prepare(
            "SELECT Path FROM Maps
            WHERE Path IS NOT NULL AND (MapHash = ?1 OR (LegacyId = ?2 AND ?2 <> ''))
            ORDER BY MapHash = ?1 DESC",
        )?;
        let paths = query.query_map([&self.map_hash, &self.map_id], |row| {
            row.get::<_, String>(0)
        })?;
        for path in paths {
            let path = in_folder(folder, &path?);
            if path.is_file() {
                return Ok(Some(path));
            }
        }
        Ok(None)
    }

    /// All integers are little-endian. Strings have their length first.
    fn parse(bytes: &[u8]) -> Result<Self> {
        let mut r = Reader(bytes);
        let version = r.u32()?;
        ensure!(
            (FIRST_VERSION..=99_999_999).contains(&version),
            "made by a version of Rhythia we don't know"
        );
        r.take::<8>()?; // when it was played
        let player = r.string()?.to_owned();
        let map_id = r.string()?.to_owned();
        r.u32()?; // map ID, online
        let start_ms = r.i32()?.max(0) as u32;
        r.string()?; // mode
        r.take::<1>()?; // passed
        let mods = read_mods(r.string()?);
        r.take::<1>()?; // whether the camera could turn
        let speed = r.f32()?;
        ensure!((0.05..=20.0).contains(&speed), "its speed is {speed}");
        r.take::<8>()?; // score
        let accuracy = r.f32()?;
        let (hits, misses) = (r.u32()?, r.u32()?);
        r.f32()?; // points
        let failed_ms = u32::try_from(r.i32()?).ok();
        let map_hash = r.string()?.to_owned();
        let pitch_lock = version < PITCH_LOCK_VERSION || r.take::<1>()? != [0];
        let count = r.u32()? as usize;
        let Some(frames) = count.checked_mul(FRAME_LENGTH).filter(|&l| l <= r.0.len()) else {
            bail!("unexpected end of file");
        };
        let mut r = Reader(&r.0[..frames]);
        let frames = (0..count).map(|_| {
            let time_ms = r.i32()?;
            let position = Vec2::new(r.f32()?, r.f32()?);
            ensure!(position.is_finite(), "the cursor isn't anywhere");
            r.f32()?; // health
            Ok(Frame {
                time_ms,
                position,
                is_hit: r.take::<1>()? != [0],
            })
        });
        let mut frames = frames.collect::<Result<Vec<_>>>()?;
        ensure!(!frames.is_empty(), "it is empty");
        frames.sort_by_key(|frame| frame.time_ms);
        Ok(Self {
            player,
            map_id,
            map_hash,
            accuracy,
            misses,
            mods,
            speed,
            pitch_lock,
            start_ms,
            failed_ms,
            judged: hits as usize + misses as usize,
            frames,
        })
    }

    /// Changes a map to how it was played, except for which part to show.
    pub fn changes(&self, part: Changes) -> Changes {
        Changes {
            speed: self.speed,
            pitch: if self.pitch_lock { 1.0 } else { self.speed },
            mods: self.mods,
            ..part
        }
    }

    /// How a map is played when it is by all of these players at once: like the
    /// first of them did. Notes are only further out if that is what everyone
    /// had, as the cursors would leave the grid otherwise.
    pub fn shared_changes(replays: &[Arc<Self>], part: Changes) -> Changes {
        let Some(first) = replays.first() else {
            return part;
        };
        let mut changes = first.changes(part);
        let is_hard_rock = |replay: &Arc<Self>| replay.mods.has(Mod::HardRock);
        if is_hard_rock(first) && !replays.iter().all(is_hard_rock) {
            changes.mods.toggle(Mod::HardRock);
        }
        changes
    }

    /// Keeps those on the same map as the first, and says how many aren't.
    pub fn on_one_map(mut replays: Vec<Self>) -> (Vec<Self>, usize) {
        let before = replays.len();
        if !replays.is_empty() {
            let first = replays.remove(0);
            replays.retain(|replay| replay.is_same_map(&first));
            replays.insert(0, first);
        }
        let others = before - replays.len();
        (replays, others)
    }

    fn is_same_map(&self, other: &Self) -> bool {
        let is_same_id = !self.map_id.is_empty() && self.map_id == other.map_id;
        is_same_id || self.map_hash == other.map_hash
    }

    /// What happens to each of the notes that are played with these changes,
    /// when the map is watched with them. `notes` are from before any changes.
    /// Also returns how many of the hits weren't on any note.
    pub fn results(&self, notes: &[Note], changes: &Changes) -> (Results, usize) {
        // This might not be how the player played it.
        let own = self.changes(*changes);
        let start = notes.partition_point(|note| note.time_ms < self.start_ms);
        let skipped = notes.partition_point(|note| note.time_ms < own.start_ms);
        let [start, end] = [start, start + self.judged].map(|i| i.saturating_sub(skipped));
        let mut hits = self.hits(&own);
        // Any from outside the part being shown are for other notes.
        let end_ms = own.end_ms.map_or(f64::INFINITY, |ms| {
            own.played_ms(ms.into()) - Results::ROUNDING_MS
        });
        hits.retain(|(time_ms, _)| (0.0..end_ms).contains(time_ms));
        let (results, unmatched) = Results::of_replay(&own.notes(notes).0, &hits, start..end);
        let scale = f64::from(own.speed) / f64::from(changes.speed);
        (results.scaled(scale), unmatched)
    }

    /// When the cursor was last seen.
    pub fn end_ms(&self) -> u32 {
        self.frames.last().map_or(0, |frame| frame.time_ms.max(0)) as u32
    }

    /// Where the cursor is while watching it with these changes.
    pub fn track(&self, changes: &Changes) -> Track {
        let scale = changes.scale() / self.changes(*changes).scale();
        let mut points: Vec<(f64, Vec2)> = Vec::with_capacity(self.frames.len());
        for frame in &self.frames {
            let time_ms = changes.played_ms(frame.time_ms.into());
            match points.last_mut() {
                Some(last) if last.0 >= time_ms => last.1 = frame.position * scale,
                _ => points.push((time_ms, frame.position * scale)),
            }
        }
        Track::new(&points)
    }

    /// When notes were hit while watching it with these changes, and where the
    /// cursor was.
    fn hits(&self, changes: &Changes) -> Vec<(f64, Vec2)> {
        let hits = self.frames.iter().filter(|frame| frame.is_hit);
        hits.map(|frame| (changes.played_ms(frame.time_ms.into()), frame.position))
            .collect()
    }
}

/// Mods that don't change what it looks like are left out.
fn read_mods(json: &str) -> Mods {
    let names: Vec<String> = serde_json::from_str(json).unwrap_or_default();
    let mods = names.iter().filter_map(|name| {
        Some(match name.as_str() {
            "mod_mirror" => Mod::Mirror,
            "mod_double_mirror" => Mod::DoubleMirror,
            "mod_hardrock" => Mod::HardRock,
            "mod_ghost" => Mod::Ghost,
            "mod_half_ghost" => Mod::HalfGhost,
            "mod_chaos" => Mod::Chaos,
            _ => return None,
        })
    });
    mods.collect()
}

/// A recorded cursor. Replays have about 60 positions per second, so it is
/// curved in between them. It never goes further than they do.
pub struct Track(Vec<Point>);

struct Point {
    time_ms: f64,
    position: Vec2,
    /// Per millisecond.
    velocity: Vec2,
}

impl Track {
    fn new(points: &[(f64, Vec2)]) -> Self {
        let mut velocities = vec![Vec2::ZERO; points.len()];
        for (velocity, near) in velocities.iter_mut().skip(1).zip(points.windows(3)) {
            let [before, here, after] = [near[0], near[1], near[2]];
            let (h0, h1) = ((here.0 - before.0) as f32, (after.0 - here.0) as f32);
            let (d0, d1) = ((here.1 - before.1) / h0, (after.1 - here.1) / h1);
            // The Fritsch-Butland mean, so that it doesn't overshoot.
            let (w0, w1) = (2.0 * h1 + h0, h1 + 2.0 * h0);
            let mean = |a: f32, b: f32| match a * b > 0.0 {
                true => (w0 + w1) / (w0 / a + w1 / b),
                false => 0.0,
            };
            *velocity = Vec2::new(mean(d0.x, d1.x), mean(d0.y, d1.y));
        }
        let points = points.iter().zip(velocities);
        let points = points.map(|(&(time_ms, position), velocity)| Point {
            time_ms,
            position,
            velocity,
        });
        Self(points.collect())
    }
}

impl Mover for Track {
    fn position(&self, time_ms: f64) -> Vec2 {
        let next = self.0.partition_point(|point| point.time_ms <= time_ms);
        let (Some(after), Some(before)) = (self.0.get(next), next.checked_sub(1)) else {
            let nearest = if next == 0 {
                self.0.first()
            } else {
                self.0.last()
            };
            return nearest.map_or(Vec2::ZERO, |point| point.position);
        };
        let before = &self.0[before];
        let length = (after.time_ms - before.time_ms) as f32;
        let t = (time_ms - before.time_ms) as f32 / length;
        let (left, moved) = (1.0 - t, t * t * (3.0 - 2.0 * t));
        before.position.lerp(after.position, moved) + before.velocity * length * t * left * left
            - after.velocity * length * t * t * left
    }
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn bytes(&mut self, count: usize) -> Result<&'a [u8]> {
        let (taken, rest) = self
            .0
            .split_at_checked(count)
            .context("unexpected end of file")?;
        self.0 = rest;
        Ok(taken)
    }

    fn take<const N: usize>(&mut self) -> Result<[u8; N]> {
        Ok(self.bytes(N)?.try_into()?)
    }

    fn u32(&mut self) -> Result<u32> {
        self.take().map(u32::from_le_bytes)
    }

    fn i32(&mut self) -> Result<i32> {
        self.take().map(i32::from_le_bytes)
    }

    fn f32(&mut self) -> Result<f32> {
        self.take().map(f32::from_le_bytes)
    }

    /// Lengths have 7 bits in each byte, and the other says if there are more.
    fn string(&mut self) -> Result<&'a str> {
        let mut length = 0;
        for shift in (0..28).step_by(7) {
            let [byte] = self.take()?;
            length |= usize::from(byte & 127) << shift;
            if byte < 128 {
                return Ok(std::str::from_utf8(self.bytes(length)?)?);
            }
        }
        bail!("a string is too long")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(version: u32, frames: &[(i32, f32, f32, u8)]) -> Vec<u8> {
        fn string(bytes: &mut Vec<u8>, text: &str) {
            bytes.push(text.len() as u8);
            bytes.extend(text.as_bytes());
        }
        let mut bytes = version.to_le_bytes().to_vec();
        bytes.extend([0; 8]);
        string(&mut bytes, "somebody");
        string(&mut bytes, "a map");
        bytes.extend([0; 8]);
        string(&mut bytes, "online_profile");
        bytes.push(1);
        string(&mut bytes, r#"["mod_ghost","mod_nofail"]"#);
        bytes.push(0);
        bytes.extend(1.25f32.to_le_bytes());
        bytes.extend([0; 12]);
        bytes.extend(3u32.to_le_bytes());
        bytes.extend(1u32.to_le_bytes());
        bytes.extend([0; 4]);
        bytes.extend((-1i32).to_le_bytes());
        string(&mut bytes, "hash");
        if version >= PITCH_LOCK_VERSION {
            bytes.push(0);
        }
        bytes.extend((frames.len() as u32).to_le_bytes());
        for (time, x, y, is_hit) in frames {
            bytes.extend(time.to_le_bytes());
            bytes.extend(x.to_le_bytes());
            bytes.extend(y.to_le_bytes());
            bytes.extend(1f32.to_le_bytes());
            bytes.push(*is_hit);
        }
        bytes
    }

    #[test]
    fn reads_a_replay() {
        let frames = [(125, 0.0, 0.0, 0), (250, 1.0, -1.0, 1), (375, 1.0, 0.5, 0)];
        let replay = Replay::parse(&file(PITCH_LOCK_VERSION, &frames)).unwrap();
        assert_eq!(replay.mods, [Mod::Ghost].into_iter().collect());
        assert_eq!((replay.judged, replay.failed_ms), (4, None));
        assert_eq!(replay.end_ms(), 375);

        let changes = replay.changes(Changes::default());
        assert_eq!((changes.speed, changes.pitch), (1.25, 1.25));
        assert_eq!(replay.hits(&changes), [(200.0, Vec2::new(1.0, -1.0))]);
        let track = replay.track(&changes);
        assert_eq!(track.position(0.0), Vec2::ZERO);
        assert_eq!(track.position(200.0), Vec2::new(1.0, -1.0));
        assert_eq!(track.position(999.0), Vec2::new(1.0, 0.5));

        let old = Replay::parse(&file(FIRST_VERSION, &frames)).unwrap();
        assert_eq!(old.changes(Changes::default()).pitch, 1.0);
    }

    #[test]
    fn finds_the_map_of_a_replay() {
        let folder = std::env::temp_dir().join(format!("rhycochet-maps-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        for name in ["other.rhc", "same.rhc"] {
            std::fs::write(folder.join(name), "").unwrap();
        }
        let database = Connection::open_in_memory().unwrap();
        let add = |hash: &str, id: &str, path: &str| {
            let row = [hash, id, path];
            database
                .execute("INSERT INTO Maps VALUES (?1, ?2, ?3)", row)
                .unwrap();
        };
        database
            .execute("CREATE TABLE Maps (MapHash, LegacyId, Path)", [])
            .unwrap();
        let replay = Replay::parse(&file(FIRST_VERSION, &[(0, 0.0, 0.0, 0)])).unwrap();
        let found = || replay.map_in(&database, &folder).unwrap();

        add("unrelated", "another map", "/same.rhc");
        add("deleted", "a map", "/deleted.rhc");
        assert_eq!(found(), None);
        add("newer", "a map", "/other.rhc");
        assert_eq!(found(), Some(folder.join("other.rhc")));
        add("hash", "a map", "/same.rhc");
        assert_eq!(found(), Some(folder.join("same.rhc")));
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn wrong_files_are_refused() {
        let file = file(PITCH_LOCK_VERSION, &[(0, 0.0, 0.0, 0), (1, 0.0, 0.0, 0)]);
        for length in 0..file.len() {
            assert!(Replay::parse(&file[..length]).is_err(), "{length}");
        }
        assert!(Replay::parse(&[0; 200]).is_err());
    }

    #[test]
    fn curves_between_positions_without_overshooting() {
        let points = [
            (0.0, Vec2::ZERO),
            (16.0, Vec2::new(0.2, 0.0)),
            (18.0, Vec2::new(0.3, 0.1)),
            (34.0, Vec2::new(1.0, 0.1)),
            (50.0, Vec2::new(1.0, 0.9)),
        ];
        let track = Track::new(&points);
        for (time_ms, position) in points {
            assert!(track.position(time_ms).abs_diff_eq(position, 1e-6));
        }
        let mut last = Vec2::ZERO;
        for i in 0..=500 {
            let position = track.position(f64::from(i) / 10.0);
            assert!(position.cmpge(last - 1e-5).all(), "{i}");
            assert!(position.cmple(Vec2::new(1.0, 0.9) + 1e-5).all(), "{i}");
            last = position;
        }
    }

    #[test]
    fn scores_are_for_one_version_of_a_map() {
        let library = Path::new("cache/maps");
        let score = Score {
            id: 1,
            played_at: String::new(),
            accuracy: 100.0,
            misses: 0,
            speed: 1.0,
            mods: Mods::default(),
            passed: true,
            map: ScoreMap {
                id: "a map".to_owned(),
                title: String::new(),
                path: Some(library.join("1.rhc")),
            },
        };
        assert!(score.is_for(&library.join("1.rhc"), "a map"));
        assert!(!score.is_for(&library.join("2.rhc"), "a map"));
        assert!(score.is_for(Path::new("downloads/map.sspm"), "a map"));
        assert!(!score.is_for(Path::new("downloads/map.sspm"), "another"));
        assert!(!score.is_for(Path::new("downloads/map.sspm"), ""));
    }
}
