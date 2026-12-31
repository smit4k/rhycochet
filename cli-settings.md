# Command line settings

| Command | What it does |
| --- | --- |
| `rhycochet [MAP]` | Shows [a form](#the-form) in the terminal to choose a map and how to play it. If you name a map then that is already chosen |
| `rhycochet launcher [MAP]` | Opens the launcher, with a map or replay selected if you name one |
| `rhycochet play [OPTIONS] <MAP>` | Plays a map in a window. Press Esc to quit, F11 for fullscreen or F3 for the [debug view](README.md#debug-view) |
| `rhycochet record [OPTIONS] <MAP>` | Saves a video of a map, which needs ffmpeg |
| `rhycochet info <MAP>` | Prints a map's title, note count and other details |

Opening `rhycochet.exe` from outside of a terminal, or dropping a file on it, opens the launcher.

Maps can be `.sspm` or `.rhc` files. `--help` works after any command, and `rhycochet --version` prints the version.

`play` takes its graphics and audio settings from the launcher. `record` takes the volume of hit sounds from there too.

## The form

Type to search for a map and press Enter to choose it. Every option is then on one page:

| Key | What it does |
| --- | --- |
| Up and down | Go to another option, or to the buttons below them |
| Left and right | Change the option |
| Enter | Opens a list to choose from, or presses a button |
| Numbers | Type an exact value, such as `1.25` or `1:30` |
| Delete | Puts the option back to its default |
| Esc | Goes back. While watching or recording, this stops it |
| Ctrl+C | Quits |

It starts with what you last chose, and shares that with the launcher. The command that does the same is shown at the bottom, and the last one you used is printed when you quit.

Replays and knockouts are only in the launcher and `play --replay` for now.

## Dance and cursor

For `play` and `record`.

| Option | Default | What it does |
| --- | --- | --- |
| `--dance <DANCE>` | `spline` | How to move from note to note. See [dances](#dances) |
| `--cursor <CURSOR>` | `solid` | How the cursor and its trail look. See [cursors](#cursors) |
| `--cursor-size <SIZE>` | `12` | How big the cursor is. Doesn't affect the `rhythia` cursor |
| `--trail-length <SCALE>` | `1` | How long the trail is compared to normal. Doesn't affect the `rhythia` cursor |
| `--tag <CURSORS>` | `1` | How many cursors take turns to play the notes, from 1 to 8 |
| `--mirror <COPIES>` | `1` | How many times to repeat everything in a circle, from 1 to 8 |

## Speed, time and mods

For `play` and `record`.

| Option | Default | What it does |
| --- | --- | --- |
| `--speed <SPEED>` | `1` | How fast the map is, from 0.5 to 2 |
| `--pitch <PITCH>` | `1` | How high the song sounds, from 0.5 to 2. The speed doesn't change this |
| `--start <TIME>` | `0` | Where in the song to start, such as `1:30` or `90` |
| `--end <TIME>` | End of the song | Where in the song to end |
| `--mods <MODS>` | None | Mods to use, with commas in between. See [mods](#mods) |

## Game and skin

For `play` and `record`.

| Option | Default | What it does |
| --- | --- | --- |
| `--my-config` | Off | Uses the settings currently selected in your copy of Rhythia |
| `--config <FILE>` | Rhythia's defaults | Uses a Rhythia skin (`.rhs`) or settings file (`.json`). Can't be used with `--my-config` |
| `--game <FILE>` | Found through Steam | Where `rhythia.exe` is |
| `--no-hud` | Off | Only shows the playfield, without what is around it |

## Recording

Only for `record`. Anything you leave out is taken from the launcher's settings. The defaults here are for if you haven't changed those.

| Option | Default | What it does |
| --- | --- | --- |
| `-o`, `--output <FILE>` | Named after the map, in `Videos\rhycochet` | Where to save the video. The file can't exist already |
| `--resolution <HEIGHT>` | `1080` | `720`, `1080`, `1440` or `2160` |
| `--fps <FPS>` | `60` | Frames per second, from 1 to 480 |
| `--quality <QUALITY>` | `medium` | `low` for the smallest files, `medium`, or `high` for the largest |
| `--encoder <ENCODER>` | `cpu` | `cpu` works on every computer. `gpu` leaves the CPU free, if your GPU can do it |

## Dances

| Dance | How it moves |
| --- | --- |
| `spline` | One smooth curve through every note |
| `flower` | Wide loops, like petals |
| `momentum` | Carries its direction through each note |
| `bezier` | Swings away from where it came from |
| `circular` | Half circles |
| `aggressive` | Overshoots more the longer there is |
| `axis` | Sideways, then up or down |
| `pippi` | Circles around within each note |
| `exgon` | Flickers all over the place |
| `linear` | Straight lines |

## Cursors

| Cursor | How it looks |
| --- | --- |
| `solid` | One colour, which slowly changes |
| `rainbow` | Leaves a rainbow behind |
| `cycle` | Quickly goes through every colour |
| `gradient` | Fades from one colour to another |
| `rhythia` | The game's own cursor and trail |

## Mods

| Mod | What it does |
| --- | --- |
| `mirror` | Swaps left and right |
| `double-mirror` | Swaps up and down as well |
| `hard-rock` | Notes are further apart |
| `ghost` | Notes vanish before they arrive |
| `half-ghost` | Notes fade a bit before they arrive |
| `chaos` | Notes fly in from all over the place |

`mirror` and `double-mirror` can't be used together, and neither can `ghost` and `half-ghost`. If you name both, the last one is used.

## Examples

```sh
rhycochet play map.sspm --dance flower --cursor rainbow --tag 2
rhycochet play map.sspm --speed 1.25 --mods hard-rock,ghost --start 1:30
rhycochet record map.sspm --my-config --resolution 1440 --fps 120 -o dance.mp4
```
