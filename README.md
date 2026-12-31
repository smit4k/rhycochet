<h1>
  <img src="assets/logo/rhycochet.png" alt="rhycochet logo" align="right" height="80">
  <br>
  rhycochet
</h1>

rhycochet plays [Rhythia](https://store.steampowered.com/app/2250500/Rhythia/) maps with a dancing cursor, and can save them as videos. It looks like the game does, down to your own skin and settings if you want them. Inspired by [danser-go](https://github.com/Wieku/danser-go).

## Examples

<!-- Replace these with links to videos. -->

coming soon

## Running rhycochet

Download the newest zip from [releases](https://github.com/smit4k/rhycochet/releases) and extract it, then open `rhycochet.exe` and pick a map.

You need:

* Windows
* Rhythia, installed from Steam. Its textures and fonts are read from your copy of the game.

The zip comes with [ffmpeg](https://ffmpeg.org), which records videos. Keep it next to `rhycochet.exe`.

Maps you have downloaded in Rhythia are listed automatically. You can also drop in `.sspm` and `.rhc` files.

To use someone's skin, drop in its `.rhs` file, or a `.json` settings file.

If Discord is open then your profile shows what you are watching or recording, which can be turned off in the settings.

It works from a terminal too. Run `rhycochet` on its own to choose a map and how to play it, then watch it or save it as a video:

```text
  Song Title   Hard   4.52 ★   2:01

  Dance       Flower
  Cursor      Rainbow
  Tag         2
› Speed       ‹ 1.25× ›               How fast the map is
  Mods        Hard rock, Ghost

  Watch    Record
```

You can also do it all in one command, which the form shows for whatever you have chosen:

```sh
rhycochet play map.sspm --dance flower --cursor rainbow
rhycochet record map.sspm --resolution 1080 --fps 60 -o dance.mp4
rhycochet play map.sspm --speed 1.25 --mods mirror,ghost --start 0:30 --end 1:15
rhycochet play map.sspm --tag 2 --mirror 4
```

See [all command line settings](cli-settings.md) for every dance, cursor, mod and other option.

## Debug view

Press F3 while a map is playing to see how well it runs, along with details about your settings, GPU, the map and the cursor. The graph shows how long each frame took in the last few seconds, with those that took much longer than the rest in red. If something looks wrong, a screenshot of this helps a lot. It is never in recorded videos.

## Building rhycochet

Install [Rust](https://rustup.rs) 1.90 or newer, then run:

```sh
git clone https://github.com/smit4k/rhycochet.git
cd rhycochet
cargo build --release
```

The program is saved as `target/release/rhycochet.exe`. To record videos, put [ffmpeg](https://ffmpeg.org/download.html) in your PATH or next to it.

## Credits

* [danser-go](https://github.com/Wieku/danser-go) by Sebastian Krajewski (Wieku), which the dances and the glowing cursor are based on
* [TechnoJo4](https://github.com/TechnoJo4), whose osu! fork the momentum dance comes from
* [Rhythia](https://www.rhythia.com), the game itself, and [its old version](https://github.com/Rhythia/sound-space-plus), which the mods are based on
* [Signalsmith Stretch](https://github.com/Signalsmith-Audio/signalsmith-stretch), which changes the speed of songs without changing their pitch, and its [Rust port](https://github.com/SludgePhD/signalsmith-stretch-rust)
* [Quicksand](https://github.com/andrew-paglinawan/QuicksandFamily), the launcher's font, under the [SIL Open Font License](assets/fonts/OFL.txt)

rhycochet is licensed under the [GPL-3.0](LICENSE). It isn't affiliated with Rhythia.
