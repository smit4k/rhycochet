//! Reads the textures, fonts and so on that are built in to the game.
//!
//! The game is a .NET program compiled ahead of time. Its files are stored
//! one after another in the executable, with an index of their names, offsets
//! and lengths elsewhere in it.

use std::collections::HashMap;
use std::fs::File;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use memchr::memmem;
use memmap2::Mmap;

const ASSEMBLY: &str = "Rhythia.Resources, Version=1.0.0.0, Culture=neutral, PublicKeyToken=null";
const NAME_PREFIX: &str = "Rhythia.Resources.";
const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

pub struct GameFiles {
    path: PathBuf,
    executable: Mmap,
    /// Where each file is in the executable.
    index: HashMap<String, (usize, usize)>,
}

impl GameFiles {
    /// Finds the game in the user's Steam libraries.
    pub fn find() -> Result<Self> {
        let path = steam_folders()
            .iter()
            .find_map(|steam| find_in(steam))
            .context("could not find Rhythia in Steam; use --game to say where rhythia.exe is")?;
        Self::open(&path)
    }

    pub fn open(path: &Path) -> Result<Self> {
        let describe = || format!("could not read the game's files from {}", path.display());
        let file = File::open(path).with_context(describe)?;
        // SAFETY: the game's executable doesn't change while we are running, as
        // Windows doesn't allow a mapped file to be written to.
        let executable = unsafe { Mmap::map(&file) }.with_context(describe)?;
        let index = read_index(&executable).with_context(describe)?;
        Ok(Self {
            path: path.to_owned(),
            executable,
            index,
        })
    }

    /// Where the game's executable is.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Takes a name as in the game's settings, like "Fonts/default.ttf".
    pub fn read(&self, name: &str) -> Result<&[u8]> {
        self.index
            .get(&name.replace(['/', '\\'], "."))
            .and_then(|&(start, length)| self.executable.get(start..start.checked_add(length)?))
            .with_context(|| format!("the game has no file called {name}"))
    }
}

/// Everywhere that Steam could be, starting with where it says it is.
fn steam_folders() -> Vec<PathBuf> {
    let mut folders = Vec::new();
    #[cfg(windows)]
    {
        use windows_registry::{CURRENT_USER, LOCAL_MACHINE};
        // Steam is a 32-bit program, which have their own part of the registry.
        for (root, key, value) in [
            (CURRENT_USER, "Software\\Valve\\Steam", "SteamPath"),
            (
                LOCAL_MACHINE,
                "SOFTWARE\\WOW6432Node\\Valve\\Steam",
                "InstallPath",
            ),
        ] {
            let folder = root.open(key).and_then(|key| key.get_string(value));
            folders.extend(folder.map(PathBuf::from));
        }
    }
    let programs = std::env::var_os("ProgramFiles(x86)");
    let programs = programs.map_or_else(|| "C:/Program Files (x86)".into(), PathBuf::from);
    folders.push(programs.join("Steam"));
    folders
}

/// Looks for the game's executable in all of a copy of Steam's libraries.
fn find_in(steam: &Path) -> Option<PathBuf> {
    let list = std::fs::read_to_string(steam.join("steamapps/libraryfolders.vdf"));
    let mut libraries = library_paths(&list.unwrap_or_default());
    libraries.push(steam.to_owned());
    libraries
        .iter()
        .map(|library| library.join("steamapps/common/rhythia/rhythia.exe"))
        // So that it only has one kind of slash, as it is shown to the user.
        .map(|path| path.components().collect::<PathBuf>())
        .find(|path| path.is_file())
}

/// Finds the folder paths in Steam's list of libraries.
fn library_paths(vdf: &str) -> Vec<PathBuf> {
    vdf.lines()
        .filter_map(|line| line.trim().strip_prefix("\"path\""))
        .map(|path| PathBuf::from(path.trim().trim_matches('"').replace("\\\\", "\\")))
        .collect()
}

fn read_index(executable: &[u8]) -> Result<HashMap<String, (usize, usize)>> {
    // Entries are the assembly's name, the file's, its offset and its length.
    let mut first_entry = vec![(ASSEMBLY.len() * 2) as u8];
    first_entry.extend(ASSEMBLY.as_bytes());
    let start =
        memmem::find(executable, &first_entry).context("it isn't a version of Rhythia we know")?;
    let mut reader = Reader(&executable[start..]);
    let mut entries = Vec::new();
    while let Some((name, offset, length)) = reader.entry() {
        entries.push((name.replacen(NAME_PREFIX, "", 1), offset, length));
    }

    // The offsets are from a point that isn't recorded, but which can be worked
    // out from any file that is recognisable, checking that the others agree.
    let images: Vec<_> = entries
        .iter()
        .filter(|(name, ..)| name.ends_with(".png"))
        .map(|&(_, offset, _)| offset)
        .collect();
    let first_image = *images.first().context("it has no textures")?;
    let base = memmem::find_iter(executable, PNG_SIGNATURE)
        .filter_map(|position| position.checked_sub(first_image))
        .find(|base| {
            images.iter().all(|offset| {
                executable
                    .get(base + offset..)
                    .is_some_and(|bytes| bytes.starts_with(PNG_SIGNATURE))
            })
        });
    let Some(base) = base else {
        bail!("could not locate its textures");
    };
    Ok(entries
        .into_iter()
        .map(|(name, offset, length)| (name, (base + offset, length)))
        .collect())
}

/// Decodes .NET's "native format".
struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    /// Returns `None` at the end of the index.
    fn entry(&mut self) -> Option<(String, usize, usize)> {
        if self.string()? != ASSEMBLY {
            return None;
        }
        Some((self.string()?, self.integer()?, self.integer()?))
    }

    fn string(&mut self) -> Option<String> {
        let length = self.integer()?;
        let bytes = self.0.split_off(..length)?;
        String::from_utf8(bytes.to_vec()).ok()
    }

    /// The number of low bits set in the first byte is how many more follow.
    fn integer(&mut self) -> Option<usize> {
        let extra_bytes = self.0.first()?.trailing_ones().min(4) as usize;
        let bytes = self.0.split_off(..=extra_bytes)?;
        let mut value = [0; 8];
        if extra_bytes == 4 {
            // The first byte is only a marker.
            value[..4].copy_from_slice(&bytes[1..]);
            Some(u64::from_le_bytes(value) as usize)
        } else {
            value[..bytes.len()].copy_from_slice(bytes);
            Some((u64::from_le_bytes(value) >> (extra_bytes + 1)) as usize)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode(value: usize) -> Vec<u8> {
        // Always using the four byte form is allowed.
        ((value as u32) << 4 | 0b0111).to_le_bytes().to_vec()
    }

    fn entry(name: &str, offset: usize, length: usize) -> Vec<u8> {
        let mut bytes = vec![(ASSEMBLY.len() * 2) as u8];
        bytes.extend(ASSEMBLY.as_bytes());
        let name = format!("{NAME_PREFIX}{name}");
        bytes.extend(encode(name.len()));
        bytes.extend(name.as_bytes());
        bytes.extend(encode(offset));
        bytes.extend(encode(length));
        bytes
    }

    #[test]
    fn finds_the_game_wherever_steam_and_its_libraries_are() {
        let folder = std::env::temp_dir().join(format!("rhycochet-test-{}", std::process::id()));
        let [steam, library] = ["Steam", "Games"].map(|name| folder.join(name));
        let game = "steamapps/common/rhythia/rhythia.exe";
        for place in [&steam, &library] {
            std::fs::create_dir_all(place.join("steamapps/common/rhythia")).unwrap();
        }
        assert_eq!(find_in(&steam), None);

        std::fs::write(steam.join(game), "").unwrap();
        assert_eq!(find_in(&steam), Some(steam.join(game)));

        std::fs::remove_file(steam.join(game)).unwrap();
        std::fs::write(library.join(game), "").unwrap();
        let path = library.to_string_lossy().replace('\\', "\\\\");
        let list = format!("\t\t\"path\"\t\t\"{path}\"\n");
        std::fs::write(steam.join("steamapps/libraryfolders.vdf"), list).unwrap();
        assert_eq!(find_in(&steam), Some(library.join(game)));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn integers() {
        for (bytes, value) in [
            (vec![0x90], 72),
            (vec![0b0000_0001, 1], 64),
            (vec![0b0000_0011, 0, 1], 8192),
            (vec![0xa7, 0xe5, 0x28, 0x06], 0x0062_8e5a),
            (vec![0x0f, 1, 0, 0, 1], 0x0100_0001),
        ] {
            assert_eq!(Reader(&bytes).integer(), Some(value));
        }
        assert_eq!(Reader(&[0b0111, 1]).integer(), None);
    }

    #[test]
    fn files_are_located_by_their_contents() {
        // A stray PNG comes first, so the first one found isn't the right one.
        let mut executable = [b"stray" as &[u8], PNG_SIGNATURE, b"padding"].concat();
        executable.extend([b"hello" as &[u8], PNG_SIGNATURE, b"1", PNG_SIGNATURE].concat());
        executable.extend(entry("Fonts.a.ttf", 100, 5));
        executable.extend(entry("Textures.b.png", 105, 9));
        executable.extend(entry("Textures.c.png", 114, 8));
        executable.extend([0; 80]);

        // The offsets above assume a base before the start of the file, which
        // can't happen, so move everything along.
        let executable = [vec![0; 200], executable].concat();
        let index = read_index(&executable).unwrap();
        let read = |name: &str| {
            let (start, length) = index[name];
            &executable[start..start + length]
        };
        assert_eq!(read("Fonts.a.ttf"), b"hello");
        assert_eq!(read("Textures.c.png"), PNG_SIGNATURE);
    }

    #[test]
    fn other_programs_are_an_error() {
        assert!(read_index(b"MZ something else").is_err());
    }

    #[test]
    fn steam_libraries() {
        let vdf = "\"0\"\n{\n\t\"path\"\t\t\"D:\\\\Steam Games\"\n\t\"label\"\t\t\"\"\n}";
        assert_eq!(library_paths(vdf), [PathBuf::from("D:\\Steam Games")]);
    }
}
