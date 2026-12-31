//! SSPM ("Sound Space Plus Map") versions 1 and 2. All integers are
//! little-endian.
//!
//! Layout reference:
//! <https://coda.io/@fogsaturate/detailed-breakdown-of-ss-clone-map-formats/sspmv2-binary-4>

use anyhow::{Context, Result, bail, ensure};
use glam::Vec2;

use super::{Map, Note};

const DIFFICULTIES: [&str; 6] = ["N/A", "Easy", "Medium", "Hard", "Logic", "Tasukete"];

pub fn parse(bytes: &[u8]) -> Result<Map> {
    let mut r = Reader::new(bytes);
    ensure!(
        bytes.starts_with(b"SS+m"),
        "not an SSPM file (wrong signature)"
    );
    r.take(4)?;

    let mut map = match r.u16()? {
        1 => parse_v1(r),
        2 => parse_v2(r),
        v => bail!("unsupported SSPM version {v}"),
    }?;
    map.notes.sort_by_key(|n| n.time_ms);
    Ok(map)
}

fn parse_v1(mut r: Reader) -> Result<Map> {
    r.take(2)?; // reserved
    let id = r.line()?.trim().to_owned();
    let title = r.line()?.trim().to_owned();
    let mappers = r
        .line()?
        .split(['&', ','])
        .map(|name| name.trim().to_owned())
        .collect();
    r.u32()?; // time of the last note
    let note_count = r.u32()?;
    let difficulty = r.u8()?;

    match r.u8()? {
        0 => {}
        2 => {
            let len = r.u64()?;
            r.take_u64(len)?;
        }
        kind => bail!("unsupported cover type {kind}"),
    }
    let audio = if r.bool()? {
        let len = r.u64()?;
        Some(r.take_u64(len)?.to_vec())
    } else {
        None
    };

    let mut notes = Vec::new();
    for i in 0..note_count {
        notes.push(read_v1_note(&mut r).with_context(|| format!("in note {i}"))?);
    }

    Ok(Map {
        id,
        title,
        mappers,
        difficulty,
        difficulty_name: standard_difficulty(difficulty),
        star_rating: 0.0,
        notes,
        audio,
    })
}

fn read_v1_note(r: &mut Reader) -> Result<Note> {
    Ok(Note {
        time_ms: r.u32()?,
        position: r.position()?,
    })
}

fn parse_v2(mut r: Reader) -> Result<Map> {
    r.take(4)?; // reserved
    r.take(20)?; // SHA-1 of the marker sections
    r.u32()?; // time of the last marker
    r.u32()?; // note count; the marker definitions tell us which are notes
    let marker_count = r.u32()?;
    let difficulty = r.u8()?;
    r.u16()?; // star rating, which isn't the one the game has now
    let has_audio = r.bool()?;
    r.bool()?; // has cover
    r.bool()?; // requires a mod

    // Offsets are from the start of the file.
    let custom_data = r.section()?;
    let audio = r.section()?;
    r.section()?; // cover
    let definitions = r.section()?;
    let markers = r.section()?;

    let id = r.string()?.trim().to_owned();
    let title = r.string()?.trim().to_owned();
    r.string()?; // song name, which in practice repeats the title
    let mapper_count = r.u16()?;
    let mappers = (0..mapper_count)
        .map(|_| r.string())
        .collect::<Result<_>>()
        .context("in mapper names")?;

    let custom_difficulty = if custom_data.len > 0 {
        find_difficulty_name(r.at(custom_data)?).context("in custom data")?
    } else {
        None
    };
    let audio = if has_audio {
        Some(r.at(audio).context("in audio")?.bytes.to_vec())
    } else {
        None
    };
    let definitions = read_definitions(r.at(definitions)?).context("in marker definitions")?;
    let notes = read_markers(r.at(markers)?, marker_count, &definitions)?;

    Ok(Map {
        id,
        title,
        mappers,
        difficulty,
        difficulty_name: custom_difficulty.unwrap_or_else(|| standard_difficulty(difficulty)),
        star_rating: 0.0,
        notes,
        audio,
    })
}

pub(super) fn standard_difficulty(id: u8) -> String {
    match DIFFICULTIES.get(usize::from(id)) {
        Some(name) => (*name).to_owned(),
        None => format!("Unknown ({id})"),
    }
}

fn find_difficulty_name(mut r: Reader) -> Result<Option<String>> {
    for _ in 0..r.u16()? {
        let id = r.string()?;
        let kind = r.u8()?;
        if kind == 0x0C {
            // Arrays are only allowed here, and nothing we need uses them.
            return Ok(None);
        }
        let value = r.value(kind)?;
        if id == "difficulty_name"
            && let Value::Text(name) = value
            && !name.trim().is_empty()
        {
            return Ok(Some(name.trim().to_owned()));
        }
    }
    Ok(None)
}

/// A kind of marker: notes are one, but maps can hold others, such as BPM
/// changes, mixed into the same list.
struct Definition {
    is_note: bool,
    value_types: Vec<u8>,
}

fn read_definitions(mut r: Reader) -> Result<Vec<Definition>> {
    let count = r.u8()?;
    let mut definitions = Vec::new();
    for _ in 0..count {
        let is_note = r.string()? == "ssp_note";
        let value_count = usize::from(r.u8()?);
        let value_types = r.take(value_count)?.to_vec();
        ensure!(r.u8()? == 0, "definition is not terminated");
        definitions.push(Definition {
            is_note,
            value_types,
        });
    }
    Ok(definitions)
}

fn read_markers(mut r: Reader, count: u32, definitions: &[Definition]) -> Result<Vec<Note>> {
    let mut notes = Vec::new();
    for i in 0..count {
        let note = read_marker(&mut r, definitions).with_context(|| format!("in marker {i}"))?;
        notes.extend(note);
    }
    Ok(notes)
}

/// Reads one marker, returning `None` if it isn't a note.
fn read_marker(r: &mut Reader, definitions: &[Definition]) -> Result<Option<Note>> {
    let time_ms = r.u32()?;
    let kind = r.u8()?;
    let definition = definitions
        .get(usize::from(kind))
        .with_context(|| format!("undefined marker type {kind}"))?;

    let mut position = None;
    for &value_type in &definition.value_types {
        if let Value::Position(p) = r.value(value_type)? {
            position.get_or_insert(p);
        }
    }
    if !definition.is_note {
        return Ok(None);
    }
    let position = position.context("note has no position")?;
    Ok(Some(Note { time_ms, position }))
}

enum Value {
    Position(Vec2),
    Text(String),
    /// Something we have no use for, but had to read to find what follows it.
    Other,
}

/// Where a part of the file is, as stored in the version 2 header.
#[derive(Clone, Copy)]
struct Section {
    offset: u64,
    len: u64,
}

struct Reader<'a> {
    /// The whole file, so that sections can be looked up from any reader.
    file: &'a [u8],
    /// What is left to read.
    bytes: &'a [u8],
}

impl<'a> Reader<'a> {
    fn new(file: &'a [u8]) -> Self {
        Self { file, bytes: file }
    }

    fn at(&self, section: Section) -> Result<Reader<'a>> {
        let range = || {
            let start = usize::try_from(section.offset).ok()?;
            let end = start.checked_add(usize::try_from(section.len).ok()?)?;
            self.file.get(start..end)
        };
        Ok(Reader {
            file: self.file,
            bytes: range().context("section is outside the file")?,
        })
    }

    fn take(&mut self, len: usize) -> Result<&'a [u8]> {
        let (taken, rest) = self
            .bytes
            .split_at_checked(len)
            .context("unexpected end of data")?;
        self.bytes = rest;
        Ok(taken)
    }

    fn take_u64(&mut self, len: u64) -> Result<&'a [u8]> {
        self.take(usize::try_from(len).context("length is too large")?)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        Ok(self.take(N)?.try_into()?)
    }

    fn u8(&mut self) -> Result<u8> {
        Ok(self.array::<1>()?[0])
    }

    fn bool(&mut self) -> Result<bool> {
        Ok(self.u8()? != 0)
    }

    fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_le_bytes(self.array()?))
    }

    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    fn u64(&mut self) -> Result<u64> {
        Ok(u64::from_le_bytes(self.array()?))
    }

    fn f32(&mut self) -> Result<f32> {
        Ok(f32::from_le_bytes(self.array()?))
    }

    fn section(&mut self) -> Result<Section> {
        Ok(Section {
            offset: self.u64()?,
            len: self.u64()?,
        })
    }

    fn string(&mut self) -> Result<String> {
        let len = self.u16()?;
        self.text(usize::from(len))
    }

    fn text(&mut self, len: usize) -> Result<String> {
        Ok(String::from_utf8_lossy(self.take(len)?).into_owned())
    }

    /// Text up to a newline, which is consumed but not returned.
    fn line(&mut self) -> Result<String> {
        let len = self
            .bytes
            .iter()
            .position(|&b| b == b'\n')
            .context("unexpected end of data")?;
        let line = self.text(len)?;
        self.take(1)?;
        Ok(line)
    }

    /// A note position, converted from the file's coordinates (0 to 2 from the
    /// top left cell, Y down) to ours (centred, Y up).
    fn position(&mut self) -> Result<Vec2> {
        let is_quantum = self.bool()?;
        let (x, y) = if is_quantum {
            (self.f32()?, self.f32()?)
        } else {
            (f32::from(self.u8()?), f32::from(self.u8()?))
        };
        ensure!(x.is_finite() && y.is_finite(), "position is not finite");
        Ok(Vec2::new(x - 1.0, 1.0 - y))
    }

    fn value(&mut self, kind: u8) -> Result<Value> {
        let fixed_len = match kind {
            0x01 => 1,
            0x02 => 2,
            0x03 | 0x05 => 4,
            0x04 | 0x06 => 8,
            0x07 => return Ok(Value::Position(self.position()?)),
            0x08 => usize::from(self.u16()?),
            0x0A => usize::try_from(self.u32()?)?,
            0x09 => return Ok(Value::Text(self.string()?)),
            0x0B => {
                let len = usize::try_from(self.u32()?)?;
                return Ok(Value::Text(self.text(len)?));
            }
            _ => bail!("unknown data type {kind:#04x}"),
        };
        self.take(fixed_len)?;
        Ok(Value::Other)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEADER_LEN: usize = 0x80;

    fn string(s: &str) -> Vec<u8> {
        let mut out = u16::try_from(s.len()).unwrap().to_le_bytes().to_vec();
        out.extend(s.as_bytes());
        out
    }

    fn grid_note(time_ms: u32, x: u8, y: u8) -> Vec<u8> {
        let mut out = time_ms.to_le_bytes().to_vec();
        out.extend([0, 0, x, y]);
        out
    }

    fn quantum_note(time_ms: u32, x: f32, y: f32) -> Vec<u8> {
        let mut out = time_ms.to_le_bytes().to_vec();
        out.extend([0, 1]);
        out.extend(x.to_le_bytes());
        out.extend(y.to_le_bytes());
        out
    }

    fn bpm_marker(time_ms: u32) -> Vec<u8> {
        let mut out = time_ms.to_le_bytes().to_vec();
        out.extend([1, 120]);
        out
    }

    fn v2(custom_data: &[u8], markers: &[Vec<u8>]) -> Vec<u8> {
        let mut metadata = string("some_id");
        metadata.extend(string("Artist - Song"));
        metadata.extend(string("Artist - Song"));
        metadata.extend(2u16.to_le_bytes());
        metadata.extend(string("one"));
        metadata.extend(string("two"));

        let mut definitions = vec![2];
        definitions.extend(string("ssp_note"));
        definitions.extend([1, 0x07, 0]);
        definitions.extend(string("ssp_bpm"));
        definitions.extend([1, 0x01, 0]);

        let mut out = b"SS+m\x02\x00".to_vec();
        out.extend([0; 4 + 20 + 4 + 4]);
        out.extend(u32::try_from(markers.len()).unwrap().to_le_bytes());
        out.extend([3, 0, 0, 1, 0, 0]);

        let sections = [custom_data, b"OggS", b"", &definitions, &markers.concat()];
        let mut offset = HEADER_LEN + metadata.len();
        for section in sections {
            out.extend((offset as u64).to_le_bytes());
            out.extend((section.len() as u64).to_le_bytes());
            offset += section.len();
        }
        assert_eq!(out.len(), HEADER_LEN);
        out.extend(metadata);
        out.extend(sections.concat());
        out
    }

    #[test]
    fn v2_metadata_and_audio() {
        let map = parse(&v2(b"", &[])).unwrap();
        assert_eq!(map.title, "Artist - Song");
        assert_eq!(map.mappers, ["one", "two"]);
        assert_eq!((map.difficulty, &*map.difficulty_name), (3, "Hard"));
        assert_eq!(map.audio.as_deref(), Some(b"OggS".as_slice()));
        assert!(map.notes.is_empty());
    }

    #[test]
    fn v2_custom_difficulty_name() {
        // The name is not the first field, so the one before must be skipped.
        let mut custom = 2u16.to_le_bytes().to_vec();
        custom.extend(string("other"));
        custom.extend([0x03, 1, 2, 3, 4]);
        custom.extend(string("difficulty_name"));
        custom.push(0x09);
        custom.extend(string("Crazy"));
        assert_eq!(parse(&v2(&custom, &[])).unwrap().difficulty_name, "Crazy");
    }

    #[test]
    fn positions_are_centred_with_y_up() {
        let map = parse(&v2(
            b"",
            &[
                grid_note(0, 0, 0),
                grid_note(1, 2, 2),
                quantum_note(2, 1.5, 0.75),
            ],
        ))
        .unwrap();
        let positions: Vec<_> = map.notes.iter().map(|n| n.position).collect();
        assert_eq!(
            positions,
            [
                Vec2::new(-1.0, 1.0),
                Vec2::new(1.0, -1.0),
                Vec2::new(0.5, 0.25)
            ]
        );
    }

    #[test]
    fn notes_are_sorted_stably_and_other_markers_skipped() {
        let map = parse(&v2(
            b"",
            &[
                grid_note(20, 0, 1),
                bpm_marker(5),
                grid_note(10, 1, 1),
                grid_note(20, 2, 1),
            ],
        ))
        .unwrap();
        let notes: Vec<_> = map
            .notes
            .iter()
            .map(|n| (n.time_ms, n.position.x))
            .collect();
        assert_eq!(notes, [(10, 0.0), (20, -1.0), (20, 1.0)]);
    }

    #[test]
    fn v1() {
        let mut bytes = b"SS+m\x01\x00\x00\x00id\nArtist - Song\none & two\n".to_vec();
        bytes.extend(700u32.to_le_bytes());
        bytes.extend(1u32.to_le_bytes());
        bytes.extend([2, 2]);
        bytes.extend(3u64.to_le_bytes());
        bytes.extend(b"PNG");
        bytes.push(1);
        bytes.extend(4u64.to_le_bytes());
        bytes.extend(b"OggS");
        bytes.extend(700u32.to_le_bytes());
        bytes.extend([0, 2, 0]);

        let map = parse(&bytes).unwrap();
        assert_eq!(map.title, "Artist - Song");
        assert_eq!(map.mappers, ["one", "two"]);
        assert_eq!(map.difficulty_name, "Medium");
        assert_eq!(map.audio.as_deref(), Some(b"OggS".as_slice()));
        assert_eq!(
            map.notes,
            [Note {
                time_ms: 700,
                position: Vec2::new(1.0, 1.0)
            }]
        );
    }

    #[test]
    fn bad_input_is_an_error() {
        assert!(parse(b"").is_err());
        assert!(parse(b"PK\x03\x04 not a map").is_err());
        assert!(parse(b"SS+m\x03\x00").is_err());
        assert!(parse(&v2(b"", &[quantum_note(0, f32::NAN, 0.0)])).is_err());

        let good = v2(b"", &[grid_note(0, 1, 1), quantum_note(5, 1.0, 1.0)]);
        assert!(parse(&good).is_ok());
        for len in 0..good.len() {
            assert!(parse(&good[..len]).is_err(), "truncated to {len} bytes");
        }
    }
}
