//! Shows what is being watched or recorded on the player's Discord profile.
//!
//! Discord listens on a pipe on the same computer. Each message is what kind it
//! is and its length, both as 32 bits, and then JSON:
//! https://github.com/discord/discord-rpc/blob/master/documentation/hard-mode.md

use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, Result, bail, ensure};
use ratatui::crossterm::terminal;
use serde_json::{Value, json};

use crate::dance::Style;
use crate::settings::name;

const APP_ID: &str = "1588022273200357552";
/// How often to look for Discord, or check that it is still there.
const CHECK: Duration = Duration::from_secs(15);
/// Discord ignores a status if there were too many before it, so when a recording
/// should end is only shown again if this much later it is this far off.
const CORRECT_AFTER: Duration = Duration::from_secs(15);
const CORRECT_BY: Duration = Duration::from_secs(5);
/// The most that Discord accepts, in UTF-16.
const MAX_TEXT: usize = 128;

// Kinds of messages.
const HANDSHAKE: u32 = 0;
const FRAME: u32 = 1;
const CLOSE: u32 = 2;
const PING: u32 = 3;
const PONG: u32 = 4;

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    ChoosingMap,
    ChangingSettings,
    Watching {
        title: String,
        what: Watching,
        ends: SystemTime,
    },
    Recording {
        title: String,
        /// `None` until there is enough to tell.
        ends: Option<SystemTime>,
    },
}

impl Status {
    /// Whether to show this instead of another that has been there for a while.
    fn replaces(&self, other: &Self, shown_for: Duration) -> bool {
        match (self, other) {
            (
                Self::Recording {
                    title,
                    ends: Some(ends),
                },
                Self::Recording {
                    title: other_title,
                    ends: Some(other_ends),
                },
            ) if title == other_title => {
                let later = ends.duration_since(*other_ends);
                let difference = later.unwrap_or_else(|earlier| earlier.duration());
                shown_for >= CORRECT_AFTER && difference >= CORRECT_BY
            }
            _ => self != other,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Watching {
    Dance(Style),
    /// The name of the player.
    Replay(String),
    /// How many players there are.
    Knockout(usize),
}

/// A connection to Discord, if it is running. The status goes away when this is
/// dropped.
pub struct Discord {
    sender: Sender<Status>,
    /// The last thing it was told to show.
    status: Status,
    since: Instant,
}

impl Discord {
    pub fn new(status: Status) -> Self {
        let (sender, receiver) = channel();
        let first = status.clone();
        // Discord can take a while to answer, which nothing should wait for.
        std::thread::spawn(move || run(first, &receiver));
        Self {
            sender,
            status,
            since: Instant::now(),
        }
    }

    /// Does nothing if it is already showing that, or close enough.
    pub fn show(&mut self, status: Status) {
        if status.replaces(&self.status, self.since.elapsed()) {
            self.status = status.clone();
            self.since = Instant::now();
            let _ = self.sender.send(status);
        }
    }
}

fn run(mut status: Status, receiver: &Receiver<Status>) {
    let mut connection = None;
    let mut is_shown = false;
    loop {
        // Discord could be closed or opened at any time, so failing only means
        // to try again later.
        let result = match &mut connection {
            None => connect().and_then(|mut new| {
                new.show(&status)?;
                connection = Some(new);
                Ok(())
            }),
            Some(connection) if is_shown => connection.check(),
            Some(connection) => connection.show(&status),
        };
        is_shown = result.is_ok();
        if result.is_err() {
            connection = None;
        }
        match receiver.recv_timeout(CHECK) {
            Ok(new) => {
                // Only the newest matters.
                status = receiver.try_iter().last().unwrap_or(new);
                is_shown = false;
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

fn connect() -> Result<Connection<File>> {
    // There is more than one if different versions of Discord are open.
    let mut pipes = (0..10).filter_map(|i| {
        let path = format!(r"\\.\pipe\discord-ipc-{i}");
        OpenOptions::new().read(true).write(true).open(path).ok()
    });
    let mut connection = Connection(pipes.next().context("Discord isn't open")?);
    connection.send(HANDSHAKE, &json!({ "v": 1, "client_id": APP_ID }))?;
    connection.answer(FRAME)?;
    Ok(connection)
}

struct Connection<T>(T);

impl<T: Read + Write> Connection<T> {
    fn show(&mut self, status: &Status) -> Result<()> {
        let message = json!({
            "cmd": "SET_ACTIVITY",
            "args": { "pid": std::process::id(), "activity": activity(status) },
            "nonce": "status",
        });
        self.send(FRAME, &message)?;
        let answer = self.answer(FRAME)?;
        // Trying again wouldn't help, and this would end up in the middle of the
        // form if that is open.
        if answer["evt"] == "ERROR" && !terminal::is_raw_mode_enabled().unwrap_or(false) {
            eprintln!(
                "Discord didn't accept the status: {}",
                answer["data"]["message"]
            );
        }
        Ok(())
    }

    fn check(&mut self) -> Result<()> {
        self.send(PING, &json!({}))?;
        self.answer(PONG)?;
        Ok(())
    }

    fn send(&mut self, kind: u32, message: &Value) -> Result<()> {
        let json = message.to_string();
        let mut bytes = Vec::with_capacity(8 + json.len());
        bytes.extend(kind.to_le_bytes());
        bytes.extend(u32::try_from(json.len())?.to_le_bytes());
        bytes.extend(json.as_bytes());
        // It has to be written all at once.
        self.0.write_all(&bytes)?;
        Ok(())
    }

    /// Waits for a message of one kind.
    fn answer(&mut self, wanted: u32) -> Result<Value> {
        loop {
            let mut header = [[0; 4]; 2];
            self.0.read_exact(header.as_flattened_mut())?;
            let [kind, length] = header.map(u32::from_le_bytes);
            ensure!(length <= 1 << 20, "Discord sent too much");
            let mut json = vec![0; length as usize];
            self.0.read_exact(&mut json)?;
            let message = serde_json::from_slice(&json)?;
            match kind {
                CLOSE => bail!("Discord closed the connection: {message}"),
                PING => self.send(PONG, &message)?,
                _ if kind == wanted => return Ok(message),
                _ => {}
            }
        }
    }
}

fn activity(status: &Status) -> Value {
    const LARGE_IMAGE: &str = "rhycochet-icon";
    let in_launcher = |details: &str| {
        json!({
            "details": details,
            "assets": { "large_image": LARGE_IMAGE, "large_text": "rhycochet" },
        })
    };
    // With only an end, Discord shows how long is left.
    let timestamps = |ends: &SystemTime| {
        let ends = ends.duration_since(SystemTime::UNIX_EPOCH);
        json!({ "end": ends.unwrap_or_default().as_millis() as u64 })
    };
    let (title, what, ends) = match status {
        Status::ChoosingMap => return in_launcher("Choosing a map"),
        Status::ChangingSettings => return in_launcher("Changing settings"),
        Status::Recording { title, ends } => {
            let mut activity = in_launcher("");
            activity["details"] = json!(text(title));
            activity["state"] = json!("Recording a video");
            if let Some(ends) = ends {
                activity["timestamps"] = timestamps(ends);
            }
            return activity;
        }
        Status::Watching { title, what, ends } => (title, what, ends),
    };
    let (state, image, hover) = match what {
        Watching::Dance(style) => {
            let hover = format!("{} dance", capitalised(&name(*style)));
            ("Watching cursor dance", "dance", hover)
        }
        Watching::Replay(player) => ("Watching replay", "replay", player.clone()),
        Watching::Knockout(players) => {
            let hover = format!("{players} players");
            ("Watching knockout", "knockout", hover)
        }
    };
    json!({
        "details": text(title),
        "state": state,
        "timestamps": timestamps(ends),
        "assets": {
            "large_image": LARGE_IMAGE,
            "large_text": "rhycochet",
            "small_image": image,
            "small_text": text(&hover),
        },
    })
}

/// Shortens text if it is too long. `None` if it is too short, as Discord
/// wouldn't accept it.
fn text(text: &str) -> Option<String> {
    let text = text.trim();
    let length = |text: &str| text.encode_utf16().count();
    if length(text) < 2 {
        return None;
    }
    if length(text) <= MAX_TEXT {
        return Some(text.to_owned());
    }
    let mut kept = text.to_owned();
    while length(&kept) >= MAX_TEXT {
        kept.pop();
    }
    Some(format!("{}…", kept.trim_end()))
}

fn capitalised(word: &str) -> String {
    let mut characters = word.chars();
    let first = characters.next().map(|first| first.to_ascii_uppercase());
    first.into_iter().chain(characters).collect()
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    fn watching(what: Watching) -> Value {
        activity(&Status::Watching {
            title: "Artist - Song".to_owned(),
            what,
            ends: SystemTime::UNIX_EPOCH + Duration::from_millis(1500),
        })
    }

    #[test]
    fn says_what_is_being_watched() {
        let dance = watching(Watching::Dance(Style::Spline));
        assert_eq!(dance["details"], "Artist - Song");
        assert_eq!(dance["state"], "Watching cursor dance");
        assert_eq!(dance["timestamps"], json!({ "end": 1500 }));
        assert_eq!(dance["assets"]["small_image"], "dance");
        assert_eq!(dance["assets"]["small_text"], "Spline dance");

        let replay = watching(Watching::Replay("Player".to_owned()));
        assert_eq!(replay["state"], "Watching replay");
        assert_eq!(replay["assets"]["small_text"], "Player");
        let knockout = watching(Watching::Knockout(12));
        assert_eq!(knockout["assets"]["small_image"], "knockout");
        assert_eq!(knockout["assets"]["small_text"], "12 players");

        let launcher = activity(&Status::ChoosingMap);
        assert_eq!(launcher["details"], "Choosing a map");
        let settings = activity(&Status::ChangingSettings);
        assert_eq!(settings["details"], "Changing settings");
        assert!(launcher["timestamps"].is_null());
        assert!(launcher["assets"]["small_image"].is_null());
    }

    fn recording(title: &str, ends: Option<u64>) -> Status {
        Status::Recording {
            title: title.to_owned(),
            ends: ends.map(|s| SystemTime::UNIX_EPOCH + Duration::from_secs(s)),
        }
    }

    #[test]
    fn says_what_is_being_recorded() {
        let activity = |ends| activity(&recording("Artist - Song", ends));
        assert_eq!(activity(None)["details"], "Artist - Song");
        assert_eq!(activity(None)["state"], "Recording a video");
        assert!(activity(None)["timestamps"].is_null());
        assert_eq!(activity(Some(2))["timestamps"], json!({ "end": 2000 }));
    }

    #[test]
    fn small_changes_to_the_time_left_are_not_shown() {
        let (soon, late) = (Duration::from_secs(1), Duration::from_secs(20));
        let old = recording("a", Some(100));
        assert!(!recording("a", Some(103)).replaces(&old, late));
        assert!(!recording("a", Some(900)).replaces(&old, soon));
        assert!(recording("a", Some(900)).replaces(&old, late));
        assert!(recording("a", Some(50)).replaces(&old, late));
        // Anything else is shown at once.
        assert!(recording("b", Some(100)).replaces(&old, soon));
        assert!(old.replaces(&recording("a", None), soon));
        assert!(Status::ChoosingMap.replaces(&old, soon));
        assert!(!Status::ChoosingMap.replaces(&Status::ChoosingMap, late));
    }

    #[test]
    fn text_fits() {
        assert_eq!(text(" Song ").as_deref(), Some("Song"));
        assert_eq!(text("x"), None);
        assert_eq!(text(&"x".repeat(128)), Some("x".repeat(128)));
        assert_eq!(text(&"x".repeat(129)), Some("x".repeat(127) + "…"));
        // These are each two in UTF-16.
        let long = text(&"🎵".repeat(100)).unwrap();
        assert_eq!(long, "🎵".repeat(63) + "…");
    }

    /// Reads what Discord says, and keeps what is said to it.
    struct Pipe(Cursor<Vec<u8>>, Vec<u8>);

    impl Read for Pipe {
        fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
            self.0.read(buffer)
        }
    }

    impl Write for Pipe {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.1.write(bytes)
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn message(kind: u32, message: Value) -> Vec<u8> {
        let mut connection = Connection(Pipe(Cursor::default(), Vec::new()));
        connection.send(kind, &message).unwrap();
        connection.0.1
    }

    #[test]
    fn answers_pings_while_waiting() {
        let ping = json!({ "n": 1 });
        let messages = [
            message(PING, ping.clone()),
            message(FRAME, json!({ "evt": "READY" })),
            message(CLOSE, json!({})),
        ];
        let pipe = Pipe(Cursor::new(messages.concat()), Vec::new());
        let mut connection = Connection(pipe);
        assert_eq!(connection.answer(FRAME).unwrap()["evt"], "READY");
        assert_eq!(connection.0.1, message(PONG, ping));
        assert!(connection.answer(FRAME).is_err());
    }
}
