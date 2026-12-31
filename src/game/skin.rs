//! Skins exported from the game, which are zip files. The settings are in one
//! called "config". Any files of the player's that those use are in folders
//! named after the setting, like "cursorSkin/a.png", other than background
//! images, which are numbered, like "backgrounds/0/a.png".

use std::collections::HashMap;
use std::io::{Cursor, Read};

use anyhow::{Context, Result, ensure};
use serde_json::Value;
use zip::ZipArchive;

const SIGNATURE: &[u8] = b"PK\x03\x04";
/// The most that a skin can have in it, as a small zip file could otherwise
/// use up all of the memory.
const MAX_SIZE: u64 = 512 << 20;

/// The settings that can name a file.
const FILE_SETTINGS: [&str; 8] = [
    "NoteSkin",
    "BorderSkin",
    "ColorSet",
    "CursorSkin",
    "CursorTrailSkin",
    "InterfaceFont",
    "HitSound",
    "MissSound",
];

/// The files in a skin, by their names in it.
pub type Files = HashMap<String, Vec<u8>>;

pub fn is_skin(bytes: &[u8]) -> bool {
    bytes.starts_with(SIGNATURE)
}

/// Returns the settings, changed to have the names of the files in the skin
/// rather than where they were on the computer it was made on.
pub fn parse(bytes: &[u8]) -> Result<(Value, Files)> {
    let mut files = unpack(bytes, MAX_SIZE)?;
    let settings = files.remove("config").context("it isn't a Rhythia skin")?;
    let mut settings = parse_settings(&settings).context("its settings can't be read")?;
    for name in FILE_SETTINGS {
        if let Some(file) = file_in(&files, name) {
            settings[name] = file.into();
        }
    }
    let images = settings.get_mut("BackgroundImages");
    let images = images.map(|images| match images.get("Value") {
        Some(_) => &mut images["Value"],
        None => images,
    });
    let images = images.and_then(Value::as_array_mut).into_iter().flatten();
    for (i, image) in images.enumerate() {
        if let (Some(file), true) = (
            file_in(&files, &format!("backgrounds/{i}")),
            image.is_object(),
        ) {
            image["Path"] = file.into();
        }
    }
    Ok((settings, files))
}

pub fn parse_settings(bytes: &[u8]) -> Result<Value> {
    let settings: Value =
        serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes))?;
    ensure!(settings.is_object(), "it isn't a list of settings");
    Ok(settings)
}

fn unpack(bytes: &[u8], mut space: u64) -> Result<Files> {
    let mut zip = ZipArchive::new(Cursor::new(bytes)).context("it is damaged")?;
    let mut files = Files::new();
    for i in 0..zip.len() {
        let file = zip.by_index(i).context("it is damaged")?;
        if file.is_dir() {
            continue;
        }
        let name = file.name()?.replace('\\', "/");
        let mut contents = Vec::new();
        // The size that it says it is could be wrong.
        file.take(space + 1)
            .read_to_end(&mut contents)
            .with_context(|| format!("{name} in it is damaged"))?;
        space = space
            .checked_sub(contents.len() as u64)
            .context("it is too large")?;
        files.insert(name, contents);
    }
    Ok(files)
}

/// Finds the file in a folder, which only ever have one.
fn file_in(files: &Files, folder: &str) -> Option<String> {
    let is_in = |name: &&String| {
        name.rsplit_once('/')
            .is_some_and(|(parent, _)| parent.eq_ignore_ascii_case(folder))
    };
    files.keys().filter(is_in).min().cloned()
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use serde_json::json;
    use zip::ZipWriter;
    use zip::write::SimpleFileOptions;

    use super::*;

    fn skin(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, contents) in files {
            zip.start_file(*name, SimpleFileOptions::default()).unwrap();
            zip.write_all(contents).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    #[test]
    fn settings_name_the_files_in_the_skin() {
        let config = json!({
            "NoteSkin": {"Value": "Textures/Game/notes/thin.png"},
            "CursorSkin": {"Value": "C:\\Users\\a\\CapoRhythia\\skins\\cursors\\same.png"},
            "InterfaceFont": {"Value": "/Users/a/CapoRhythia/skins/fonts/b.otf"},
            "BackgroundImages": {"Value": [
                {"Path": "C:\\same.png", "TintRed": 5},
                {"Path": "Textures/b.png"},
                {"Path": "C:\\c.png"},
            ]},
        });
        let bytes = skin(&[
            ("config", config.to_string().as_bytes()),
            ("cursorSkin/same.png", b"cursor"),
            ("interfaceFont/b.otf", b"font"),
            ("backgrounds/0/same.png", b"first"),
            ("backgrounds/2/c.png", b"third"),
        ]);
        assert!(is_skin(&bytes));
        let (settings, files) = parse(&bytes).unwrap();
        assert_eq!(settings["NoteSkin"], config["NoteSkin"]);
        assert_eq!(settings["CursorSkin"], "cursorSkin/same.png");
        assert_eq!(settings["InterfaceFont"], "interfaceFont/b.otf");
        let images = json!([
            {"Path": "backgrounds/0/same.png", "TintRed": 5},
            {"Path": "Textures/b.png"},
            {"Path": "backgrounds/2/c.png"},
        ]);
        assert_eq!(settings["BackgroundImages"]["Value"], images);
        assert_eq!(files["cursorSkin/same.png"], b"cursor");
        assert_eq!(files["backgrounds/0/same.png"], b"first");
    }

    #[test]
    fn bad_input_is_an_error() {
        assert!(parse(&skin(&[("other", b"{}")])).is_err());
        assert!(parse(&skin(&[("config", b"[1]")])).is_err());
        let good = skin(&[("config", b"\xef\xbb\xbf{}")]);
        assert!(parse(&good).is_ok());
        for length in 0..good.len() {
            assert!(parse(&good[..length]).is_err(), "{length} bytes");
        }
    }

    #[test]
    fn size_is_limited() {
        let bytes = skin(&[("a", &[0; 60]), ("b", &[0; 40])]);
        assert!(unpack(&bytes, 100).is_ok());
        assert!(unpack(&bytes, 99).is_err());
    }
}
