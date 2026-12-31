//! The command that does the same as the form, to start and to copy.

use std::ffi::OsString;
use std::path::Path;

use super::values::Values;
use crate::changes::format_time;
use crate::dance::{Cursor, Options};
use crate::launcher::Look;
use crate::settings::name;

/// What comes after `rhycochet`. Anything at its default is left out. `game` is
/// where the game is, if it had to be asked for.
pub fn play(map: &Path, values: &Values, game: Option<&Path>) -> Vec<OsString> {
    let mut arguments = vec!["play".into(), map.into()];
    add_shared(&mut arguments, values, game);
    arguments
}

/// Everything about the video is here, as `record` gets the rest from what the
/// launcher was last set to.
pub fn record(map: &Path, values: &Values, game: Option<&Path>, output: &Path) -> Vec<OsString> {
    let mut arguments = vec!["record".into(), map.into()];
    add_shared(&mut arguments, values, game);
    let video = values.video;
    add(
        &mut arguments,
        "--resolution",
        video.resolution[1].to_string(),
    );
    add(&mut arguments, "--fps", video.fps.to_string());
    add(&mut arguments, "--quality", name(video.quality));
    add(&mut arguments, "--encoder", name(video.encoder));
    if values.output.is_some() {
        add(&mut arguments, "-o", output);
    }
    arguments
}

fn add(arguments: &mut Vec<OsString>, option: &str, value: impl Into<OsString>) {
    arguments.extend([option.into(), value.into()]);
}

fn add_shared(arguments: &mut Vec<OsString>, values: &Values, game: Option<&Path>) {
    let (dance, default) = (&values.dance, Options::default());
    if dance.style != default.style {
        add(arguments, "--dance", name(dance.style));
    }
    if dance.cursor != default.cursor {
        add(arguments, "--cursor", name(dance.cursor));
    }
    if dance.cursor != Cursor::Rhythia {
        if dance.size != default.size {
            add(arguments, "--cursor-size", dance.size.to_string());
        }
        if dance.length != default.length {
            add(arguments, "--trail-length", dance.length.to_string());
        }
    }
    if dance.tag != default.tag {
        add(arguments, "--tag", dance.tag.to_string());
    }
    if dance.mirror != default.mirror {
        add(arguments, "--mirror", dance.mirror.to_string());
    }
    let changes = &values.changes;
    if changes.speed != 1.0 {
        add(arguments, "--speed", changes.speed.to_string());
    }
    if changes.pitch != 1.0 {
        add(arguments, "--pitch", changes.pitch.to_string());
    }
    let mods: Vec<_> = changes.mods.iter().map(name).collect();
    if !mods.is_empty() {
        add(arguments, "--mods", mods.join(","));
    }
    if changes.start_ms > 0 {
        add(arguments, "--start", format_time(changes.start_ms));
    }
    if let Some(end_ms) = changes.end_ms {
        add(arguments, "--end", format_time(end_ms));
    }
    match &values.look {
        Look::Stock => {}
        Look::Current => arguments.push("--my-config".into()),
        Look::File(path) => add(arguments, "--config", path),
    }
    if !values.show_hud {
        arguments.push("--no-hud".into());
    }
    if let Some(game) = game {
        add(arguments, "--game", game);
    }
}

/// As it would be typed.
pub fn line(arguments: &[OsString]) -> String {
    let mut line = "rhycochet".to_owned();
    for argument in arguments {
        line.push(' ');
        line.push_str(&quoted(&argument.to_string_lossy()));
    }
    line
}

fn quoted(argument: &str) -> String {
    let is_plain = |c: char| c.is_alphanumeric() || "-_.:\\/".contains(c);
    if argument.contains(['$', '`']) {
        // PowerShell looks for variables in the other kind.
        format!("'{}'", argument.replace('\'', "''"))
    } else if argument.chars().all(is_plain) {
        argument.to_owned()
    } else {
        format!("\"{argument}\"")
    }
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;
    use crate::changes::Mod;
    use crate::dance::Style;
    use crate::launcher::saved::Saved;

    fn values() -> Values {
        Values::from_saved(&Saved::from_json(&Value::Null))
    }

    #[test]
    fn defaults_are_left_out() {
        let arguments = play(Path::new("a.sspm"), &values(), None);
        assert_eq!(line(&arguments), "rhycochet play a.sspm");
    }

    #[test]
    fn has_everything_that_was_chosen() {
        let mut values = values();
        values.dance = Options {
            style: Style::Flower,
            cursor: Cursor::Rainbow,
            size: 9.5,
            length: 1.0,
            tag: 2,
            mirror: 4,
        };
        values.changes.speed = 1.25;
        values.changes.pitch = 0.8;
        values.changes.mods = [Mod::HardRock, Mod::Ghost].into_iter().collect();
        values.changes.start_ms = 90_500;
        values.changes.end_ms = Some(120_000);
        values.look = Look::Current;
        values.show_hud = false;
        let play = play(Path::new("a b.sspm"), &values, Some(Path::new("r.exe")));
        let shared = "--dance flower --cursor rainbow --cursor-size 9.5 --tag 2 --mirror 4 \
                      --speed 1.25 --pitch 0.8 --mods \"hard-rock,ghost\" --start 1:30.5 \
                      --end 2:00 --my-config --no-hud --game r.exe";
        assert_eq!(line(&play), format!("rhycochet play \"a b.sspm\" {shared}"));
        values.output = Some("c".to_owned());
        let record = record(Path::new("a.sspm"), &values, None, Path::new("c.mp4"));
        assert!(
            line(&record)
                .ends_with("--resolution 1080 --fps 60 --quality medium --encoder cpu -o c.mp4")
        );
    }

    #[test]
    fn odd_names_are_quoted() {
        assert_eq!(quoted("it's $5"), "'it''s $5'");
        assert_eq!(quoted("it's"), "\"it's\"");
        assert_eq!(quoted("C:\\maps\\a.sspm"), "C:\\maps\\a.sspm");
        assert_eq!(quoted("a(b).sspm"), "\"a(b).sspm\"");
    }
}
